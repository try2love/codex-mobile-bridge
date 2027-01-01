use super::client::HostedClient;
use super::*;
use serde_json::json;
use tokio::io::{DuplexStream, ReadHalf, WriteHalf, duplex, split};

async fn private_client(f: &Fixture) -> (HostedClient, tokio::task::JoinHandle<io::Result<()>>) {
    let (client, server) = duplex(256 * 1024);
    let identity = f.control().identity().unwrap();
    let expected = identity.clone();
    let control = f.control();
    let task = tokio::spawn(async move {
        super::control::serve_admitted(server, control, identity, &"a".repeat(64), || Ok(())).await
    });
    let client =
        HostedClient::connect_admitted(client, expected, &"a".repeat(64), Duration::from_secs(2))
            .await
            .unwrap();
    (client, task)
}
type Input = Frames<ReadHalf<DuplexStream>>;

#[tokio::test]
async fn private_transport_preserves_the_app_and_current_client_contract() {
    let mut f = Fixture::new(true);
    f.ready().await;
    let (client, server) = private_client(&f).await;
    let client = Arc::new(crate::app_server::AppServerClient::from_hosted(client));
    assert!(client.hosted_identity().is_some());
    let mut events = client.subscribe();
    let query_client = client.clone();
    let query = tokio::spawn(async move {
        query_client
            .request(
                query_client.generation(),
                "thread/read",
                json!({"threadId":"fixture","includeTurns":false}),
                Duration::from_secs(2),
                None,
            )
            .await
    });
    let request = f.next_native().await;
    assert_eq!(request["method"], "thread/read");
    f.native(json!({"id":request["id"],"result":{"thread":{"id":"fixture"}}}))
        .await;
    assert_eq!(query.await.unwrap().unwrap()["thread"]["id"], "fixture");
    f.native(json!({"method":"turn/started","params":{"threadId":"fixture","turn":{"id":"turn"}}}))
        .await;
    assert_eq!(f.next_app().await["method"], "turn/started");
    assert!(
        matches!(tokio::time::timeout(Duration::from_secs(2), events.recv()).await.unwrap().unwrap(), crate::app_server::Incoming::Message { value, .. } if value["method"] == "turn/started")
    );
    client.close().await;
    server.await.unwrap().unwrap();
    f.app(json!({"id":"app-after-private-close","method":"thread/read","params":{}}))
        .await;
    let request = f.next_native().await;
    f.native(json!({"id":request["id"],"result":{}})).await;
    assert_eq!(f.next_app().await["id"], "app-after-private-close");
    f.finish().await;
}

#[tokio::test]
async fn private_admission_rejects_wrong_token_and_old_protocol_before_native_work() {
    let mut f = Fixture::new(true);
    f.ready().await;
    for (protocol, token) in [
        (control::PROTOCOL, "b".repeat(64)),
        ("cmb-codex-hosted/0", "a".repeat(64)),
    ] {
        let (mut client, server) = duplex(8192);
        let identity = f.control().identity().unwrap();
        let expected = identity.clone();
        let control = f.control();
        let task = tokio::spawn(async move {
            control::serve_admitted(server, control, expected, &"a".repeat(64), || Ok(())).await
        });
        write_frame(&mut client, &json!({"op":"hello","protocol":protocol,"generation":identity.generation,"token":token})).await.unwrap();
        assert_eq!(
            task.await.unwrap().unwrap_err().kind(),
            io::ErrorKind::PermissionDenied
        );
    }
    assert!(
        tokio::time::timeout(Duration::from_millis(40), f.native_input.next())
            .await
            .is_err()
    );
    f.finish().await;
}

#[tokio::test]
async fn a_received_write_reply_survives_immediate_private_eof() {
    use super::control::{PROTOCOL, ServerFrame, send};
    let mut f = Fixture::new(true);
    f.ready().await;
    let identity = f.control().identity().unwrap();
    for acknowledged in [false, true] {
        let (stream, peer) = duplex(4096);
        let (reader, mut writer) = split(peer);
        let mut frames = Frames::new(reader);
        send(
            &mut writer,
            &ServerFrame::Hello {
                protocol: PROTOCOL.into(),
                identity: identity.clone(),
                pending: vec![],
            },
        )
        .await
        .unwrap();
        let client = HostedClient::connect_admitted(
            stream,
            identity.clone(),
            &"a".repeat(64),
            Duration::from_secs(2),
        )
        .await
        .unwrap();
        assert_eq!(frames.next().await.unwrap().unwrap()["op"], "hello");
        let mut events = client.subscribe();
        let mut write = std::pin::pin!(client.request(
            client.generation(),
            "turn/interrupt",
            json!({"threadId":"fixture","turnId":"turn"}),
            Duration::from_secs(2),
            None,
        ));
        let frame = tokio::select! {
            result = &mut write => panic!("write completed before its reply: {result:?}"),
            frame = frames.next() => frame.unwrap().unwrap(),
        };
        if acknowledged {
            send(
                &mut writer,
                &ServerFrame::Reply {
                    id: frame["id"].as_u64().unwrap(),
                    result: Ok(json!({})),
                },
            )
            .await
            .unwrap();
        }
        writer.shutdown().await.unwrap();
        // Hold the caller until the reader has handled every frame and EOF.
        let event = tokio::time::timeout(Duration::from_secs(2), events.recv())
            .await
            .unwrap()
            .unwrap();
        assert!(matches!(
            event,
            crate::app_server::Incoming::Disconnected { .. }
        ));
        if acknowledged {
            assert_eq!(write.await.unwrap(), json!({}));
        } else {
            assert!(matches!(write.await, Err(AppServerError::UnknownResult(_))));
        }
    }
    f.finish().await;
}

#[tokio::test]
async fn private_unknown_write_is_never_replayed_and_late_reply_is_isolated() {
    let mut f = Fixture::new(true);
    f.ready().await;
    let (client, server) = private_client(&f).await;
    let client = Arc::new(client);
    let submitter = client.clone();
    let write = tokio::spawn(async move {
        submitter
            .request(
                submitter.generation(),
                "turn/interrupt",
                json!({"threadId":"fixture","turnId":"turn"}),
                Duration::from_millis(60),
                None,
            )
            .await
    });
    let request = f.next_native().await;
    assert_eq!(request["method"], "turn/interrupt");
    assert!(matches!(
        write.await.unwrap(),
        Err(AppServerError::UnknownResult(_))
    ));
    f.native(json!({"id":request["id"],"result":{}})).await;
    assert!(
        tokio::time::timeout(Duration::from_millis(60), f.native_input.next())
            .await
            .is_err()
    );
    assert!(
        tokio::time::timeout(Duration::from_millis(40), f.app_input.next())
            .await
            .is_err()
    );
    client.close().await;
    server.await.unwrap().unwrap();
    f.finish().await;
}

#[tokio::test]
async fn private_item_read_requires_one_current_pending_approval_until_reply() {
    let mut f = Fixture::new(true);
    let generation = f.ready().await;
    let thread = Uuid::new_v4();
    let (client, server) = private_client(&f).await;
    let client = Arc::new(client);
    let read = |params: Value| {
        let client = client.clone();
        async move {
            client
                .request(
                    client.generation(),
                    "thread/items/read",
                    params,
                    Duration::from_secs(2),
                    None,
                )
                .await
        }
    };
    let params = json!({
        "threadId":thread,"turnId":"turn","itemIds":["item"],"deferImages":true,
        "deferOutput":{"commandExecution":true,"mcpToolCall":true}
    });
    let mut approval = json!({"id":17,"method":"item/fileChange/requestApproval",
        "params":{"threadId":thread,"turnId":"turn","itemId":"item","startedAtMs":1}});
    let mut legacy = approval.clone();
    legacy["id"] = json!(16);
    legacy["params"]
        .as_object_mut()
        .unwrap()
        .remove("startedAtMs");
    f.native(legacy.clone()).await;
    assert_eq!(f.next_app().await, legacy);
    assert!(
        f.control()
            .pending_requests(generation)
            .await
            .unwrap()
            .is_empty()
    );
    assert!(matches!(
        read(params.clone()).await,
        Err(AppServerError::NotSent(_))
    ));

    f.native(approval.clone()).await;
    assert_eq!(f.next_app().await, approval);
    for (field, value) in [
        ("threadId", json!(Uuid::new_v4())),
        ("turnId", json!("other")),
        ("itemIds", json!(["another"])),
        ("itemIds", json!(["item", "another"])),
        ("itemId", json!("item")),
        ("deferImages", json!(false)),
        (
            "deferOutput",
            json!({"commandExecution":false,"mcpToolCall":true}),
        ),
    ] {
        let mut invalid = params.clone();
        invalid[field] = value;
        assert!(
            matches!(read(invalid).await, Err(AppServerError::NotSent(_))),
            "{field}"
        );
    }
    let query = tokio::spawn(read(params.clone()));
    let request = f.next_native().await;
    assert_eq!(request["method"], "thread/items/read");
    assert_eq!(request["params"], params);
    let page = json!({"data":[{"turnId":"turn","item":{"id":"item","type":"fileChange","status":"inProgress",
        "changes":[{"path":"file.txt","kind":{"type":"add"},"diff":"+line"}]}}]});
    f.native(json!({"id":request["id"],"result":page})).await;
    assert_eq!(query.await.unwrap().unwrap(), page);
    assert_eq!(
        f.control().pending_requests(generation).await.unwrap(),
        vec![approval.clone()]
    );
    f.app(json!({"id":17,"result":{"decision":"decline"}}))
        .await;
    assert_eq!(f.next_native().await["id"], 17);
    assert!(matches!(
        read(params.clone()).await,
        Err(AppServerError::NotSent(_))
    ));

    approval["method"] = json!("item/commandExecution/requestApproval");
    approval["params"]["kind"] = json!("command");
    approval["id"] = json!(18);
    f.native(approval.clone()).await;
    assert_eq!(f.next_app().await, approval);
    let late = tokio::spawn(read(params.clone()));
    let request = f.next_native().await;
    let resolved =
        json!({"method":"serverRequest/resolved","params":{"threadId":thread,"requestId":18}});
    f.native(resolved.clone()).await;
    assert_eq!(f.next_app().await, resolved);
    // Even exact ID reuse must not revive an outstanding read.
    f.native(approval.clone()).await;
    assert_eq!(f.next_app().await, approval);
    f.native(json!({"id":request["id"],"result":page})).await;
    assert!(matches!(
        late.await.unwrap(),
        Err(AppServerError::Protocol(_))
    ));
    approval["id"] = json!(19);
    f.native(approval.clone()).await;
    assert_eq!(f.next_app().await, approval);
    assert!(matches!(
        read(params).await,
        Err(AppServerError::NotSent(_))
    ));
    client.close().await;
    server.await.unwrap().unwrap();
    f.finish().await;
}

#[tokio::test]
async fn reconnect_recovers_only_the_pending_file_revision_and_preserves_the_app_answer() {
    let mut f = Fixture::new(true);
    let generation = f.ready().await;
    let thread = Uuid::new_v4();
    let changes =
        json!([{"path":"a.txt","kind":{"type":"update","move_path":"b.txt"},"diff":"+new"}]);
    let started = json!({"method":"item/started","params":{
        "threadId":thread,"turnId":"turn","startedAtMs":1,
        "item":{"type":"fileChange","id":"patch","status":"inProgress",
                "changes":[{"path":"a.txt","kind":{"type":"add"},"diff":"old"}]}
    }});
    let mut updated = json!({"method":"item/fileChange/patchUpdated","params":{
        "threadId":thread,"turnId":"turn","itemId":"patch","changes":changes
    }});
    updated["params"]["changes"][0]["internal"] = json!("private");
    let approval = json!({"id":31,"method":"item/fileChange/requestApproval","params":{
        "threadId":thread,"turnId":"turn","itemId":"patch","startedAtMs":2
    }});
    for event in [started, updated.clone(), approval.clone()] {
        f.native(event.clone()).await;
        assert_eq!(f.next_app().await, event);
    }
    let (client, server) = private_client(&f).await;
    let client = Arc::new(client);
    let read =
        || {
            let client = client.clone();
            tokio::spawn(async move {
                client.request(client.generation(), "thread/items/read", json!({
                "threadId":thread,"turnId":"turn","itemIds":["patch"],"deferImages":true,
                "deferOutput":{"commandExecution":true,"mcpToolCall":true}
            }), Duration::from_secs(2), None).await
            })
        };
    let mut unrelated = updated.clone();
    unrelated["params"]["threadId"] = json!(Uuid::new_v4());
    f.native(unrelated.clone()).await;
    assert_eq!(f.next_app().await, unrelated);
    let first = read();
    let query = f.next_native().await;
    f.native(json!({"id":query["id"],"result":{"data":[]}}))
        .await;
    let page = first.await.unwrap().unwrap();
    assert_eq!(
        page,
        json!({"data":[{"turnId":"turn","item":{
            "id":"patch","status":"inProgress","type":"fileChange","changes":changes
        }}]})
    );
    let late = read();
    let query = f.next_native().await;
    updated["params"]["changes"][0]["diff"] = json!("+changed");
    f.native(updated.clone()).await;
    assert_eq!(f.next_app().await, updated);
    f.native(json!({"id":query["id"],"result":page})).await;
    assert!(matches!(
        late.await.unwrap(),
        Err(AppServerError::Protocol(_))
    ));
    let control = f.control();
    assert!(
        control
            .pending_requests(generation)
            .await
            .unwrap()
            .is_empty()
    );
    assert!(matches!(
        control
            .respond(
                generation,
                json!(31),
                thread,
                "turn".into(),
                json!({"decision":"accept"}),
                Duration::from_secs(1)
            )
            .await,
        Err(AppServerError::NotSent(_))
    ));
    let answer = json!({"id":31,"result":{"decision":"cancel"}});
    f.app(answer.clone()).await;
    assert_eq!(f.next_native().await, answer);
    client.close().await;
    server.await.unwrap().unwrap();
    f.finish().await;
}

#[tokio::test]
async fn private_approval_competition_consumes_one_exact_typed_native_request() {
    let mut f = Fixture::new(true);
    f.ready().await;
    let (first, first_server) = private_client(&f).await;
    let (second, second_server) = private_client(&f).await;
    let first = Arc::new(first);
    let second = Arc::new(second);
    let thread = Uuid::new_v4();
    let mut a = first.subscribe();
    let mut b = second.subscribe();
    f.native(
        json!({"id":81,"method":"item/commandExecution/requestApproval","params":{
            "threadId":thread,"turnId":"turn","itemId":"cmd","startedAtMs":1,
            "kind":"command","command":"git status"
        }}),
    )
    .await;
    assert_eq!(f.next_app().await["id"], 81);
    a.recv().await.unwrap();
    b.recv().await.unwrap();
    let a = first.clone();
    let b = second.clone();
    let a = tokio::spawn(async move {
        a.respond_to_server_request(a.generation(), &json!(81), json!({"decision":"accept"}))
            .await
    });
    let b = tokio::spawn(async move {
        b.respond_to_server_request(b.generation(), &json!(81), json!({"decision":"decline"}))
            .await
    });
    let result = f.next_native().await;
    assert_eq!(result["id"], 81);
    let results = [a.await.unwrap(), b.await.unwrap()];
    assert_eq!(results.iter().filter(|r| r.is_ok()).count(), 1);
    assert!(
        results
            .iter()
            .any(|r| matches!(r, Err(AppServerError::NotSent(_))))
    );
    f.app(json!({"id":81,"result":{"decision":"accept"}})).await;
    assert!(
        tokio::time::timeout(Duration::from_millis(40), f.native_input.next())
            .await
            .is_err()
    );
    assert!(matches!(
        first
            .respond_to_server_request(
                first.generation(),
                &json!("81"),
                json!({"decision":"accept"})
            )
            .await,
        Err(AppServerError::NotSent(_))
    ));
    first.close().await;
    second.close().await;
    first_server.await.unwrap().unwrap();
    second_server.await.unwrap().unwrap();
    f.finish().await;
}

#[tokio::test]
async fn private_connections_revoke_on_app_reinitialization_and_process_proof_failure() {
    let mut f = Fixture::new(true);
    f.ready().await;
    let (client, server) = private_client(&f).await;
    f.app(json!({"id":"app-next-initialize","method":"initialize","params":{}}))
        .await;
    assert_eq!(f.next_native().await["method"], "initialize");
    assert_eq!(
        tokio::time::timeout(Duration::from_secs(2), server)
            .await
            .unwrap()
            .unwrap()
            .unwrap_err()
            .kind(),
        io::ErrorKind::PermissionDenied
    );
    client.close().await;
    f.finish().await;

    let mut f = Fixture::new(true);
    f.ready().await;
    let (mut client, stream) = duplex(8192);
    let control = f.control();
    let expected = control.identity().unwrap();
    let generation = expected.generation;
    let server = tokio::spawn(async move {
        control::serve_admitted(stream, control, expected, &"a".repeat(64), || {
            Err(control::invalid())
        })
        .await
    });
    let _ = write_frame(&mut client, &json!({"op":"hello","protocol":control::PROTOCOL,"generation":generation,"token":"a".repeat(64)})).await;
    assert_eq!(
        server.await.unwrap().unwrap_err().kind(),
        io::ErrorKind::PermissionDenied
    );
    assert!(
        tokio::time::timeout(Duration::from_millis(40), f.native_input.next())
            .await
            .is_err()
    );
    f.finish().await;
}

#[tokio::test]
async fn approval_snapshots_follow_native_thread_and_turn_lifetimes() {
    let mut f = Fixture::new(true);
    let generation = f.ready().await;
    let control = f.control();
    let thread = Uuid::new_v4();
    let other = Uuid::new_v4();
    let approval = |id: i64, owner: Uuid| {
        json!({
            "id":id,"method":"item/commandExecution/requestApproval",
            "params":{"threadId":owner,"turnId":"current","itemId":"command",
                "kind":"command","startedAtMs":1}
        })
    };
    let survivor = approval(1, other);
    f.native(survivor.clone()).await;
    assert_eq!(f.next_app().await, survivor);
    for (index, notice) in [
        json!({"method":"thread/closed","params":{"threadId":thread}}),
        json!({"method":"thread/reverted","params":{"threadId":thread}}),
        json!({"method":"thread/status/changed","params":{"threadId":thread,"status":{"type":"notLoaded"}}}),
        json!({"method":"turn/completed","params":{"threadId":thread,"turn":{"id":"current"}}}),
        json!({"method":"serverRequest/resolved","params":{"threadId":thread,"requestId":6}}),
    ].into_iter().enumerate() {
        let id = index as i64 + 2;
        let request = approval(id, thread);
        f.native(request.clone()).await;
        assert_eq!(f.next_app().await, request);
        for unrelated in [
            json!({"method":"serverRequest/resolved","params":{"threadId":other,"requestId":id}}),
            json!({"method":"turn/completed","params":{"threadId":thread,"turn":{"id":"earlier"}}}),
            json!({"method":"thread/status/changed","params":{"threadId":thread,"status":{"type":"idle"}}}),
        ] {
            f.native(unrelated.clone()).await;
            assert_eq!(f.next_app().await, unrelated);
        }
        assert!(control.pending_requests(generation).await.unwrap().contains(&request));
        f.native(notice.clone()).await;
        assert_eq!(f.next_app().await, notice);
        assert_eq!(control.pending_requests(generation).await.unwrap(), vec![survivor.clone()]);
        assert!(matches!(control.respond(generation, json!(id), thread, "current".into(),
            json!({"decision":"cancel"}), Duration::from_secs(1)).await, Err(AppServerError::NotSent(_))));
    }
    f.finish().await;
}

#[tokio::test]
async fn private_reconnect_observes_only_current_native_pending_approvals() {
    let mut f = Fixture::new(true);
    let generation = f.ready().await;
    let thread = Uuid::new_v4();
    let request = json!({"id":"pending-before-connect","method":"item/tool/requestUserInput","params":{
        "threadId":thread,"turnId":"turn","itemId":"input","isBlocking":true,"questions":[]
    }});
    f.native(request.clone()).await;
    assert_eq!(f.next_app().await, request);
    assert_eq!(
        f.control().pending_requests(generation).await.unwrap(),
        vec![request.clone()]
    );
    let (client, server) = private_client(&f).await;
    let mut events = client.subscribe();
    assert!(
        matches!(events.recv().await.unwrap(), crate::app_server::Incoming::Message { value, .. } if value == request)
    );
    let client = Arc::new(client);
    let answerer = client.clone();
    let answer = tokio::spawn(async move {
        answerer
            .respond_to_server_request(
                answerer.generation(),
                &json!("pending-before-connect"),
                json!({"answers":{}}),
            )
            .await
    });
    assert_eq!(f.next_native().await["id"], "pending-before-connect");
    answer.await.unwrap().unwrap();
    client.close().await;
    server.await.unwrap().unwrap();
    let (client, server) = private_client(&f).await;
    let mut events = client.subscribe();
    assert!(
        tokio::time::timeout(Duration::from_millis(40), events.recv())
            .await
            .is_err()
    );
    client.close().await;
    server.await.unwrap().unwrap();
    f.finish().await;
}

#[tokio::test]
async fn private_cancel_before_send_never_reaches_the_native_writer() {
    let mut f = Fixture::new(true);
    f.ready().await;
    let (client, server) = private_client(&f).await;
    let cancelled = crate::app_server::RequestCancellation::default();
    cancelled.cancel();
    assert!(matches!(
        client
            .request(
                client.generation(),
                "turn/interrupt",
                json!({"threadId":"fixture","turnId":"turn"}),
                Duration::from_secs(1),
                Some(&cancelled)
            )
            .await,
        Err(AppServerError::NotSent(_))
    ));
    assert!(
        tokio::time::timeout(Duration::from_millis(40), f.native_input.next())
            .await
            .is_err()
    );
    client.close().await;
    server.await.unwrap().unwrap();
    f.finish().await;
}
struct Fixture {
    home: tempfile::TempDir,
    control: Option<HostedControl>,
    app_input: Input,
    app_output: WriteHalf<DuplexStream>,
    native_input: Input,
    native_output: WriteHalf<DuplexStream>,
    task: Option<tokio::task::JoinHandle<io::Result<()>>>,
}
impl Drop for Fixture {
    fn drop(&mut self) {
        if let Some(task) = &self.task {
            task.abort();
        }
    }
}
impl Fixture {
    fn new(execution: bool) -> Self {
        let home = tempfile::tempdir().unwrap();
        let (host, control) = StdioHost::new(home.path().to_owned(), 41, execution);
        let (app, host_app) = duplex(128 * 1024);
        let (native, host_native) = duplex(128 * 1024);
        let (app_reader, app_output) = split(app);
        let (native_reader, native_output) = split(native);
        let (app_read, app_write) = split(host_app);
        let (native_read, native_write) = split(host_native);
        let task = tokio::spawn(host.forward(app_read, app_write, native_read, native_write));
        Self {
            home,
            control: Some(control),
            app_input: Frames::new(app_reader),
            app_output,
            native_input: Frames::new(native_reader),
            native_output,
            task: Some(task),
        }
    }
    fn control(&self) -> HostedControl {
        self.control.as_ref().unwrap().clone()
    }
    async fn app(&mut self, value: Value) {
        write_frame(&mut self.app_output, &value).await.unwrap();
    }
    async fn native(&mut self, value: Value) {
        write_frame(&mut self.native_output, &value).await.unwrap();
    }
    async fn next_native(&mut self) -> Value {
        tokio::time::timeout(Duration::from_secs(3), self.native_input.next())
            .await
            .unwrap()
            .unwrap()
            .unwrap()
    }
    async fn next_app(&mut self) -> Value {
        tokio::time::timeout(Duration::from_secs(3), self.app_input.next())
            .await
            .unwrap()
            .unwrap()
            .unwrap()
    }
    async fn ready(&mut self) -> Uuid {
        self.app(json!({"id":"app-initialize","method":"initialize","params":{"clientInfo":{"name":"Codex Desktop"}}})).await;
        let request = self.next_native().await;
        assert_ne!(request["id"], "app-initialize");
        self.native(json!({"id":request["id"],"result":{"codexHome":self.home.path(),"userAgent":"Codex Desktop/0.180.0"}})).await;
        assert_eq!(self.next_app().await["id"], "app-initialize");
        let proof = self.next_native().await;
        assert_eq!(proof["method"], "server/diagnostics");
        self.native(json!({"id":proof["id"],"result":{"process":{"id":41}}}))
            .await;
        let mut state = self.control().state;
        let result = tokio::time::timeout(
            Duration::from_secs(3),
            state.wait_for(|value| value.is_some()),
        )
        .await
        .unwrap()
        .unwrap();
        result.as_ref().unwrap().generation
    }
    async fn finish(mut self) {
        self.app_output.shutdown().await.unwrap();
        tokio::time::timeout(Duration::from_secs(3), self.task.take().unwrap())
            .await
            .unwrap()
            .unwrap()
            .unwrap();
    }
}

#[tokio::test]
async fn sidebar_and_archive_use_only_the_selected_thread_and_current_fields() {
    let thread = Uuid::new_v4();
    for execution in [false, true] {
        let mut f = Fixture::new(execution);
        let generation = f.ready().await;
        let control = f.control();
        let limit = Duration::from_secs(2);
        for (method, params, write) in [
            (
                "project/list",
                json!({"cursor":null,"limit":100,"path":"elsewhere"}),
                false,
            ),
            (
                "threadSection/list",
                json!({"cursor":false,"limit":100}),
                false,
            ),
            ("thread/archive", json!({"threadId":thread}), false),
            (
                "thread/metadata/update",
                json!({"threadId":thread,"gitInfo":{}}),
                true,
            ),
            (
                "thread/metadata/update",
                json!({"threadId":thread,"projectId":"p","daybreakEnabled":true}),
                true,
            ),
            (
                "thread/section/move",
                json!({"threadId":thread,"sectionId":null,"beforeThreadId":thread}),
                true,
            ),
            (
                "thread/archive",
                json!({"threadId":thread,"disconnect":true}),
                true,
            ),
            ("thread/unarchive", json!({"threadId":Uuid::nil()}), true),
            ("project/create", json!({"name":"p"}), true),
            ("threadSection/delete", json!({"id":"s"}), true),
        ] {
            assert!(
                matches!(
                    control
                        .request(generation, method, params, write, limit)
                        .await,
                    Err(AppServerError::NotSent(_))
                ),
                "{method}"
            );
        }
        for (method, params, write) in [
            ("project/list", json!({"limit":100,"cursor":null}), false),
            (
                "threadSection/list",
                json!({"limit":100,"cursor":"next"}),
                false,
            ),
            (
                "thread/metadata/update",
                json!({"threadId":thread,"projectId":"p"}),
                true,
            ),
            (
                "thread/metadata/update",
                json!({"threadId":thread,"projectId":""}),
                true,
            ),
            (
                "thread/section/move",
                json!({"threadId":thread,"sectionId":null}),
                true,
            ),
            ("thread/archive", json!({"threadId":thread}), true),
            ("thread/unarchive", json!({"threadId":thread}), true),
        ] {
            if write && !execution {
                assert!(matches!(
                    control
                        .request(generation, method, params, write, limit)
                        .await,
                    Err(AppServerError::NotSent(_))
                ));
                continue;
            }
            let client = control.clone();
            let payload = params.clone();
            let task = tokio::spawn(async move {
                client
                    .request(generation, method, payload, write, limit)
                    .await
            });
            let frame = f.next_native().await;
            assert_eq!(frame["method"], method);
            assert_eq!(frame["params"], params);
            f.native(json!({"id":frame["id"],"result":{}})).await;
            task.await.unwrap().unwrap();
        }
        f.finish().await;
    }
}

#[tokio::test]
async fn only_the_app_initializes_and_private_responses_never_reach_it() {
    let mut f = Fixture::new(true);
    let generation = f.ready().await;
    let control = f.control();
    for (method, params, execution) in [
        ("initialize", json!({}), true),
        ("thread/resume", json!({}), true),
        ("thread/goal/set", json!({}), true),
        ("thread/goal/clear", json!({}), true),
        ("thread/read", json!({"includeTurns":true}), false),
        ("thread/read", json!({"includeTurns":false}), false),
        (
            "thread/read",
            json!({"threadId":"fixture","includeTurns":false,"includeHistory":true}),
            false,
        ),
        ("account/read", json!({"refreshToken":true}), false),
        ("account/read", json!({"refreshToken":"false"}), false),
        (
            "account/read",
            json!({"refreshToken":false,"accountId":"other"}),
            false,
        ),
        ("account/login/start", json!({"type":"chatgpt"}), true),
        ("account/rateLimits/read", Value::Null, false),
        ("account/rateLimits/read", json!({}), false),
        (
            "account/rateLimits/read",
            json!({"excludeResetCreditDetails":false}),
            false,
        ),
        (
            "account/rateLimits/read",
            json!({"excludeResetCreditDetails":true,"threadId":"other"}),
            false,
        ),
        (
            "account/rateLimits/read",
            json!({"excludeResetCreditDetails":true,"supportsLunaReserve":true}),
            false,
        ),
        (
            "skills/list",
            json!({"cwds":["fixture"],"forceRefresh":false}),
            false,
        ),
        (
            "account/rateLimits/read",
            json!({"refreshToken":true}),
            false,
        ),
        ("turn/start", json!({}), false),
    ] {
        assert!(matches!(
            control
                .request(
                    generation,
                    method,
                    params,
                    execution,
                    Duration::from_secs(1)
                )
                .await,
            Err(AppServerError::NotSent(_))
        ));
    }
    let query = tokio::spawn(async move {
        control
            .request(
                generation,
                "thread/read",
                json!({"threadId":"fixture","includeTurns":false}),
                false,
                Duration::from_secs(2),
            )
            .await
    });
    let request = f.next_native().await;
    assert_eq!(request["method"], "thread/read");
    let notice = json!({"method":"thread/status/changed","params":{"threadId":"fixture","status":{"type":"idle"}}});
    f.native(notice.clone()).await;
    f.native(json!({"id":request["id"],"result":{"thread":{"id":"fixture"}}}))
        .await;
    assert_eq!(
        query.await.unwrap().unwrap()["result"]["thread"]["id"],
        "fixture"
    );
    assert_eq!(f.next_app().await, notice);
    assert!(
        tokio::time::timeout(Duration::from_millis(30), f.app_input.next())
            .await
            .is_err()
    );
    f.finish().await;
}

#[tokio::test]
async fn quota_is_a_read_only_request_with_no_account_mutation_or_app_response() {
    let mut fixture = Fixture::new(false);
    let generation = fixture.ready().await;
    let control = fixture.control();
    let query = tokio::spawn(async move {
        control
            .request(
                generation,
                "account/rateLimits/read",
                json!({"excludeResetCreditDetails":true}),
                false,
                Duration::from_secs(2),
            )
            .await
    });
    let request = fixture.next_native().await;
    assert_eq!(request["method"], "account/rateLimits/read");
    assert_eq!(request["params"], json!({"excludeResetCreditDetails":true}));
    let result = json!({"rateLimitsByLimitId":{"codex":{"primary":{"usedPercent":12,"windowDurationMins":300}}}});
    fixture
        .native(json!({"id":request["id"],"result":result}))
        .await;
    assert_eq!(query.await.unwrap().unwrap()["result"], result);
    assert!(
        tokio::time::timeout(Duration::from_millis(30), fixture.next_app())
            .await
            .is_err()
    );
    fixture.finish().await;
}

#[tokio::test]
async fn a_partial_native_frame_survives_control_select_cancellation() {
    let mut f = Fixture::new(true);
    let generation = f.ready().await;
    f.native_output
        .write_all(b"{\"method\":\"fixture-notice\",\"params\":")
        .await
        .unwrap();
    let control = f.control();
    let query = tokio::spawn(async move {
        control
            .request(
                generation,
                "thread/list",
                json!({}),
                false,
                Duration::from_secs(2),
            )
            .await
    });
    let request = f.next_native().await;
    f.native_output
        .write_all("{\"text\":\"分段😀\"}}\n".as_bytes())
        .await
        .unwrap();
    f.native(json!({"id":request["id"],"result":{"data":[]}}))
        .await;
    assert_eq!(f.next_app().await["params"]["text"], "分段😀");
    assert_eq!(query.await.unwrap().unwrap()["result"]["data"], json!([]));
    f.finish().await;
}

#[tokio::test]
async fn numeric_and_string_approvals_are_distinct_and_consumed_once() {
    let mut f = Fixture::new(true);
    let generation = f.ready().await;
    let thread = Uuid::new_v4();
    for id in [json!(7), json!("7")] {
        let request = json!({"id":id,"method":"item/commandExecution/requestApproval","params":{
            "threadId":thread,"turnId":"turn-a","itemId":"item-a","kind":"command",
            "startedAtMs":1,"command":"git status"
        }});
        f.native(request.clone()).await;
        assert_eq!(f.next_app().await, request);
    }
    let control = f.control();
    for (candidate, turn) in [(Uuid::new_v4(), "turn-a"), (thread, "turn-b")] {
        assert!(matches!(
            control
                .respond(
                    generation,
                    json!(7),
                    candidate,
                    turn.into(),
                    json!({"decision":"accept"}),
                    Duration::from_secs(1)
                )
                .await,
            Err(AppServerError::NotSent(_))
        ));
    }
    control
        .respond(
            generation,
            json!(7),
            thread,
            "turn-a".into(),
            json!({"decision":"accept"}),
            Duration::from_secs(1),
        )
        .await
        .unwrap();
    assert_eq!(
        f.next_native().await,
        json!({"id":7,"result":{"decision":"accept"}})
    );
    assert!(matches!(
        control
            .respond(
                generation,
                json!(7),
                thread,
                "turn-a".into(),
                json!({"decision":"accept"}),
                Duration::from_secs(1)
            )
            .await,
        Err(AppServerError::NotSent(_))
    ));
    f.app(json!({"id":7,"result":{"decision":"accept"}})).await;
    f.app(json!({"id":"7","result":{"decision":"decline"}}))
        .await;
    assert_eq!(
        f.next_native().await,
        json!({"id":"7","result":{"decision":"decline"}})
    );
    assert!(
        tokio::time::timeout(Duration::from_millis(30), f.native_input.next())
            .await
            .is_err()
    );
    f.finish().await;
}

#[tokio::test]
async fn timeouts_are_unknown_and_late_replies_are_not_replayed_or_leaked() {
    let mut f = Fixture::new(true);
    let generation = f.ready().await;
    let control = f.control();
    let query = tokio::spawn(async move {
        control
            .request(
                generation,
                "thread/name/set",
                json!({"threadId":"fixture","name":"new-name"}),
                true,
                Duration::from_millis(200),
            )
            .await
    });
    let first = f.next_native().await;
    assert!(matches!(
        query.await.unwrap(),
        Err(AppServerError::UnknownResult(_))
    ));
    f.native(json!({"id":first["id"],"result":{}})).await;
    f.app(json!({"id":1,"method":"thread/list","params":{}}))
        .await;
    let second = f.next_native().await;
    assert_eq!(second["method"], "thread/list");
    assert_ne!(first["id"], second["id"]);
    f.native(json!({"id":second["id"],"result":{"data":[]}}))
        .await;
    assert_eq!(f.next_app().await, json!({"id":1,"result":{"data":[]}}));
    assert!(
        tokio::time::timeout(Duration::from_millis(30), f.app_input.next())
            .await
            .is_err()
    );
    f.finish().await;
}

#[tokio::test]
async fn dropping_all_controllers_does_not_end_the_app_connection() {
    let mut f = Fixture::new(false);
    let generation = f.ready().await;
    assert!(matches!(
        f.control()
            .request(
                generation,
                "turn/start",
                json!({}),
                true,
                Duration::from_secs(1)
            )
            .await,
        Err(AppServerError::NotSent(_))
    ));
    drop(f.control.take());
    f.app(json!({"id":"app-read","method":"thread/list","params":{}}))
        .await;
    let request = f.next_native().await;
    f.native(json!({"id":request["id"],"result":{"data":[]}}))
        .await;
    assert_eq!(f.next_app().await["id"], "app-read");
    f.finish().await;
}

#[test]
fn current_home_and_native_process_proof_are_both_required() {
    let home = tempfile::tempdir().unwrap();
    let other = tempfile::tempdir().unwrap();
    for (version, path, pid, accepted) in [
        ("0.179.9", home.path(), 41, true),
        ("0.180.0-alpha.4", home.path(), 41, true),
        ("0.181.0-alpha.1", home.path(), 41, true),
        ("0.180.0", other.path(), 41, false),
        ("0.180.0", home.path(), 42, false),
    ] {
        let mut router = Router::new(home.path().to_owned(), 41, true);
        let mut actions = router
            .route_app(json!({"id":1,"method":"initialize","params":{}}))
            .unwrap();
        let native = actions.pop().unwrap();
        let Action::Native(request) = native else {
            panic!("native request missing");
        };
        let actions = router.route_native(json!({"id":request["id"],"result":{"codexHome":path,"userAgent":format!("Codex Desktop/{version}")}})).unwrap();
        let mut generation = Uuid::nil();
        for action in actions {
            if let Action::Native(probe) = action {
                let proof = router
                    .route_native(json!({"id":probe["id"],"result":{"process":{"id":pid}}}))
                    .unwrap();
                if let [Action::Identity(Some(identity))] = proof.as_slice() {
                    assert_eq!(identity.version, version);
                    generation = identity.generation;
                }
            }
        }
        assert_eq!(
            router
                .request(generation, "thread/list", json!({}), false)
                .is_ok(),
            accepted
        );
    }
}

#[tokio::test]
async fn frame_cancellation_keeps_already_consumed_bytes() {
    let (mut writer, reader) = duplex(4096);
    let mut frames = Frames::new(reader);
    writer.write_all(b"{\"method\":\"partial\"").await.unwrap();
    assert!(
        tokio::time::timeout(Duration::from_millis(30), frames.next())
            .await
            .is_err()
    );
    assert_eq!(frames.bytes, b"{\"method\":\"partial\"");
    writer.write_all(b",\"params\":{}}\n").await.unwrap();
    assert_eq!(
        frames.next().await.unwrap().unwrap(),
        json!({"method":"partial","params":{}})
    );
}

#[test]
fn a_late_initialize_response_cannot_authorize_a_new_app_epoch() {
    let home = tempfile::tempdir().unwrap();
    let mut router = Router::new(home.path().to_owned(), 41, true);
    let start = |router: &mut Router, id: &str| {
        let mut actions = router
            .route_app(json!({"id":id,"method":"initialize","params":{}}))
            .unwrap();
        let Action::Native(value) = actions.pop().unwrap() else {
            panic!("request missing");
        };
        value
    };
    let first = start(&mut router, "first");
    let second = start(&mut router, "second");
    let actions = router.route_native(json!({"id":first["id"],"result":{"codexHome":home.path(),"userAgent":"Codex Desktop/0.180.0"}})).unwrap();
    assert_eq!(actions.len(), 1);
    assert!(matches!(&actions[0],Action::App(value) if value["id"] == "first"));
    let actions = router
        .route_native(
            json!({"id":second["id"],"error":{"code":-32600,"message":"already initialized"}}),
        )
        .unwrap();
    assert_eq!(actions.len(), 1);
    assert!(
        router
            .request(Uuid::new_v4(), "thread/list", json!({}), false)
            .is_err()
    );
}

#[tokio::test]
async fn a_lost_native_stream_leaves_dispatched_writes_unknown() {
    let mut f = Fixture::new(true);
    let generation = f.ready().await;
    let control = f.control();
    let request = tokio::spawn(async move {
        control
            .request(
                generation,
                "thread/name/set",
                json!({"threadId":"fixture","name":"new-name"}),
                true,
                Duration::from_secs(2),
            )
            .await
    });
    assert_eq!(f.next_native().await["method"], "thread/name/set");
    f.native_output.shutdown().await.unwrap();
    assert!(matches!(
        request.await.unwrap(),
        Err(AppServerError::UnknownResult(_))
    ));
    tokio::time::timeout(Duration::from_secs(2), f.task.take().unwrap())
        .await
        .unwrap()
        .unwrap()
        .unwrap();
    assert!(f.control().identity().is_none());
}
