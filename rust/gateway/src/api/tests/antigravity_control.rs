#![cfg(any(windows, target_os = "linux"))]
use super::*;
use native_fixture::Fixture;

const CID: &str = "12345678-1234-4234-9234-123456789012";
const BASE: &str = "/api/desktop-sessions/antigravity";

mod side_chat;

fn state(active: bool, command: &str) -> Value {
    let mut summary = json!({"trajectoryId":"native-trajectory","stepCount":3,"status":"CASCADE_RUN_STATUS_IDLE"});
    if active {
        summary["status"] = json!("CASCADE_RUN_STATUS_RUNNING");
        summary["waitingSteps"] = json!([{"stepIndex":2,"step":{"requestedInteraction":{"runCommand":{}},"runCommand":{"proposedCommandLine":command,"private":"hidden"}}}]);
    }
    json!({"trajectorySummaries":{(CID):summary}})
}

fn models() -> Value {
    json!({"userStatus":{"userId":"synthetic","cascadeModelConfigData":{"clientModelConfigs":[
        {"modelId":"gem-low","label":"Fixture Model (Low)","modelOrAlias":{"model":"MODEL_LOW"}},
        {"modelId":"gem-high","label":"Fixture Model (High)","modelOrAlias":{"model":"MODEL_HIGH"}}
    ]}}})
}

fn commands() -> Value {
    json!({"commands":[
        {"title":"Check","description":"Verify changes","info":{"name":"check","type":"SLASH_COMMAND_TYPE_SKILL","workflowPath":"native-only"}},
        {"info":{"name":"compact","type":"SLASH_COMMAND_TYPE_SYSTEM"}},
        {"info":{"name":"plan","type":"SLASH_COMMAND_TYPE_SYSTEM"}},
        {"info":{"name":"goal","type":"SLASH_COMMAND_TYPE_SYSTEM"}}
    ]})
}

#[tokio::test]
async fn antigravity_commands_are_projected_and_rechecked_with_the_selected_effort()
-> anyhow::Result<()> {
    let Some(native) = Fixture::start()? else {
        return Ok(());
    };
    let (fixture, page) = connected(&native, state(false, "")).await?;
    let settings = json!({"id":Uuid::new_v4(),"sessionId":native.id,"model":"gem","effort":"high","modelCatalogIdentity":page["modelCatalogIdentity"]});
    let server = native.serve_requests(1, |method, _| {
        assert_eq!(method, "GetUserStatus");
        models()
    })?;
    assert_eq!(post(&fixture, "settings", settings).await.0, StatusCode::OK);
    server.join().unwrap();
    let current = detail(&fixture, &native, state(false, "")).await;
    let check = |body: Value| {
        assert_eq!(
            body,
            json!({"enablePersonal":true,"cascadeId":CID,"cascadeConfig":{"plannerConfig":{"requestedModel":{"model":"MODEL_HIGH"}}}})
        );
        commands()
    };
    let server = native.serve_requests(2, move |method, body| match method {
        "GetUserStatus" => models(),
        "GetSlashCommands" => check(body),
        _ => panic!("unexpected RPC"),
    })?;
    let route = format!("{BASE}/catalog?sessionId={}&section=commands", native.id);
    let (code, result) = api_request(&fixture, Method::GET, &route, Value::Null).await;
    assert_eq!(code, StatusCode::OK, "{result}");
    assert_eq!(result["skills"][0]["id"], "check");
    assert!(!result.to_string().contains("native-only"));
    server.join().unwrap();
    let mut send = current["session"]["sendTarget"].clone();
    send["id"] = json!(Uuid::new_v4());
    send["sessionId"] = json!(native.id);
    send["text"] = json!("verify");
    send["mode"] = json!("send");
    send["plugins"] = json!(["check"]);
    send["workMode"] = json!("plan");
    let server = native.serve_requests(4, move |method, _| match method {
        "GetUserStatus" => models(),
        "GetAllCascadeTrajectories" => state(false, ""),
        "GetSlashCommands" => json!({"commands":[]}),
        _ => panic!("stale command dispatched"),
    })?;
    assert_eq!(
        post(&fixture, "send", send.clone()).await.0,
        StatusCode::CONFLICT
    );
    server.join().unwrap();
    let server = native.serve_requests(7, move |method, body| match method {
        "GetUserStatus" => models(),
        "GetAllCascadeTrajectories" => state(false, ""),
        "GetSlashCommands" => check(body),
        "SendUserCascadeMessage" => {
            assert_eq!(
                body["items"],
                json!([
                    {"item":{"slashCommand":{"info":commands()["commands"][2]["info"]}}},
                    {"item":{"slashCommand":{"info":commands()["commands"][0]["info"]}}},
                    {"text":" verify"}
                ])
            );
            assert_eq!(
                body["cascade_config"]["planner_config"]["requested_model"]["model"],
                "MODEL_HIGH"
            );
            json!({})
        }
        _ => panic!("unexpected RPC"),
    })?;
    let (code, result) = post(&fixture, "send", send).await;
    assert_eq!(code, StatusCode::OK, "{result}");
    server.join().unwrap();
    Ok(())
}

pub(super) fn serve_browser(
    native: &Fixture,
    project: std::path::PathBuf,
    png: &'static str,
) -> anyhow::Result<()> {
    let mut waiting = true;
    let mut active = true;
    let mut sent = false;
    let mut side = None;
    let mut side_sent = false;
    let brain = native.home.join(".gemini/antigravity/brain");
    let uri = url::Url::from_directory_path(&project).unwrap();
    let metadata = json!({"workspaceUris":[uri.as_str()]});
    native.serve_requests(256, move |method, body| match method {
        "GetUserStatus" => {
            let mut status = models();
            status["userStatus"]["name"] = json!("Fixture Account");
            status
        }
        "RetrieveUserQuotaSummary" => json!({"response":{"groups":[{"displayName":"Fixture Model",
                "buckets":[{"window":"5h","remainingFraction":0.25}]}]}}),
        "GetSlashCommands" => commands(),
        "GetAllCascadeTrajectories" => {
            let mut summary = state(active, "fixture-command");
            summary["trajectorySummaries"][CID]["trajectoryType"] = json!("CORTEX_TRAJECTORY_TYPE_CASCADE");
            summary["trajectorySummaries"][CID]["trajectoryMetadata"] = metadata.clone();
            if side_sent {
                side_chat::add_child(&mut summary,side.as_deref().unwrap());
            }
            if !waiting {
                summary["trajectorySummaries"][CID]["waitingSteps"] = json!([]);
            }
            if sent {
                summary["trajectorySummaries"][CID]["stepCount"] = json!(4);
                summary["trajectorySummaries"][CID]["lastUserInputStepIndex"] = json!(3);
            }
            summary
        }
        "HandleCascadeUserInteraction" => {
            assert!(waiting && active);
            assert_eq!(body["interaction"]["runCommand"]["confirm"], false);
            waiting = false;
            json!({})
        }
        "CancelCascadeInvocation" => {
            assert!(!waiting && active);
            assert_eq!(body["cascade_id"], CID);
            active = false;
            json!({})
        }
        "StartCascade" => {
            assert!(side.is_none() && sent);
            assert_eq!(body["baseTrajectoryIdentifier"]["cascadeId"],CID);
            side = Some(body["cascadeId"].as_str().unwrap().to_owned());
            json!({"cascadeId":side})
        }
        "GetCascadeTrajectory" => {
            assert_eq!(body["cascadeId"],json!(side));
            json!({"trajectory":{"cascadeId":side,"trajectoryType":"CORTEX_TRAJECTORY_TYPE_SIDE_QUESTION",
                "metadata":metadata,"parentReferences":[{"trajectoryType":"CORTEX_TRAJECTORY_TYPE_CASCADE","conversationId":CID}]}})
        }
        "SendUserCascadeMessage" if side.is_some() => {
            assert!(!side_sent);
            assert_eq!(body["cascadeId"],json!(side));
            assert_eq!(body["cascadeConfig"]["plannerConfig"]["requestedModel"]["model"],"MODEL_HIGH");
            assert_eq!(body["items"],json!([{"text":"Separate question"}]));
            let logs=brain.join(side.as_deref().unwrap()).join(".system_generated/logs");
            std::fs::create_dir_all(&logs).unwrap();
            std::fs::write(logs.join("transcript.jsonl"),json!({"type":"USER_INPUT","content":"Separate question"}).to_string()).unwrap();
            side_sent=true;
            json!({})
        }
        "SendUserCascadeMessage" => {
            assert!(!waiting && !active && !sent);
            assert_eq!(body["cascade_id"], CID);
            assert_eq!(
                body["cascade_config"]["planner_config"]["requested_model"]["model"],
                "MODEL_HIGH"
            );
            assert_eq!(
                body["media"],
                json!([{"mime_type":"image/png", "inline_data":png,
                "description":"picture.png", "display_name":"picture.png"}])
            );
            let items = body["items"].as_array().unwrap();
            assert_eq!(items.len(), 2);
            let uri = items[0]["item"]["file"]["absolute_uri"].as_str().unwrap();
            let file = url::Url::parse(uri).unwrap().to_file_path().unwrap();
            assert_eq!(
                file.canonicalize().unwrap(),
                project.join("report.md").canonicalize().unwrap()
            );
            let upload = items[1]["text"]
                .as_str()
                .unwrap()
                .strip_prefix(" Fixture follow up\n\n@")
                .unwrap()
                .trim_matches('"');
            assert_eq!(std::fs::read(upload).unwrap(), b"fixture document");
            sent = true;
            active = true;
            json!({})
        }
        _ => panic!("unexpected RPC"),
    })?;
    Ok(())
}

pub(super) fn event(native: &Fixture, kind: crate::HookKind) -> anyhow::Result<crate::HookEvent> {
    let transcript = native
        .home
        .join(".gemini")
        .join("antigravity")
        .join("brain")
        .join(CID)
        .join(".system_generated")
        .join("logs")
        .join("transcript.jsonl");
    let body = json!({"conversationId":CID,"rootConversationId":CID,"hookEventName":kind.native_name(),
        "transcriptPath":transcript,"invocationNum":1,"initialNumSteps":3,
        "terminationReason":"NO_TOOL_CALL","fullyIdle":true,"executionNum":0,"continuationActive":false});
    crate::HookEvent::parse(kind, &serde_json::to_vec(&body)?)
}

fn reads(native: &Fixture, summary: Value) -> std::thread::JoinHandle<()> {
    native
        .serve_requests(2, move |method, _| match method {
            "GetUserStatus" => json!({"userStatus":{"userId":"synthetic"}}),
            "GetAllCascadeTrajectories" => summary.clone(),
            _ => panic!("unexpected native write: {method}"),
        })
        .unwrap()
}

async fn post(fixture: &ApiFixture, op: &str, body: Value) -> (StatusCode, Value) {
    api_request(fixture, Method::POST, &format!("{BASE}/{op}"), body).await
}

async fn connected(native: &Fixture, initial: Value) -> anyhow::Result<(ApiFixture, Value)> {
    let fixture = api_fixture_with_native_home(tempfile::tempdir()?, None, Some(&native.home));
    let enable = json!({"provider":"antigravity","enabled":true});
    assert_eq!(
        api_request(&fixture, Method::POST, "/api/clients", enable)
            .await
            .0,
        StatusCode::OK
    );
    let server = reads(native, initial.clone());
    let resume = json!({"sessionId":native.id,"id":Uuid::new_v4()});
    assert_eq!(post(&fixture, "resume", resume).await.0, StatusCode::OK);
    server.join().unwrap();
    let page = detail(&fixture, native, initial).await;
    Ok((fixture, page))
}

async fn detail(fixture: &ApiFixture, native: &Fixture, state: Value) -> Value {
    let server = reads(native, state);
    let route = format!("{BASE}/detail?sessionId={}", native.id);
    let (status, page) = api_request(fixture, Method::GET, &route, Value::Null).await;
    assert_eq!(status, StatusCode::OK, "{page}");
    server.join().unwrap();
    page
}

#[tokio::test]
async fn antigravity_hook_only_injects_for_the_live_session_and_never_replays() -> anyhow::Result<()>
{
    use crate::HookKind;
    let Some(native) = Fixture::start()? else {
        return Ok(());
    };
    let summary = |active: bool| {
        let mut value = state(active, "test");
        let row = &mut value["trajectorySummaries"][CID];
        row["lastUserInputStepIndex"] = json!(1);
        row["waitingSteps"] = json!([]);
        value
    };
    let (fixture, page) = connected(&native, summary(true)).await?;
    assert_eq!(page["capabilities"]["queue"], false);
    let pre = event(&native, HookKind::PreInvocation)?;
    let mut invalid = serde_json::to_value(&pre)?;
    invalid["artifactDirectoryPath"] =
        json!(native.home.join(".gemini/antigravity-ide/brain").join(CID));
    assert!(
        antigravity::hook(&fixture.service, serde_json::from_value(invalid)?)
            .await
            .is_err()
    );
    let server = reads(&native, summary(true));
    assert_eq!(
        antigravity::hook(&fixture.service, pre.clone()).await?,
        json!({})
    );
    server.join().unwrap();
    let page = detail(&fixture, &native, summary(true)).await;
    assert_eq!(
        page["capabilities"]["sendModes"],
        json!({"send":false,"queue":true,"steer":true})
    );
    let message = |mode: &str, text: &str| {
        json!({"sessionId":native.id,"id":Uuid::new_v4(),"text":text,"mode":mode,
        "expectedTurnId":page["session"]["sendTarget"]["expectedTurnId"],"modelRevision":page["session"]["sendTarget"]["modelRevision"]})
    };
    assert_eq!(
        post(&fixture, "send", message("queue", "/compact")).await.0,
        StatusCode::BAD_REQUEST
    );
    let first = message("queue", "later");
    let second = message("steer", "now");
    for body in [&first, &second, &first] {
        let server = reads(&native, summary(true));
        let (code, reply) = post(&fixture, "send", body.clone()).await;
        assert_eq!(code, StatusCode::OK, "{reply}");
        assert_eq!(reply["status"], "queued");
        server.join().unwrap();
    }
    for _ in 0..2 {
        let page = detail(&fixture, &native, summary(true)).await;
        assert_eq!(page["queued"].as_array().unwrap().len(), 2);
        assert_eq!(page["session"]["queuedCount"], 2);
    }
    let post_event = event(&native, HookKind::PostInvocation)?;
    for expected in [
        json!({"injectSteps":[{"userMessage":"now"}],"terminationBehavior":"force_continue"}),
        json!({}),
    ] {
        let mut value = summary(true);
        value["trajectorySummaries"][CID]["stepCount"] = json!(9);
        let server = reads(&native, value);
        assert_eq!(
            antigravity::hook(&fixture.service, post_event.clone()).await?,
            expected
        );
        server.join().unwrap();
    }
    let mut stop = event(&native, HookKind::Stop)?;
    stop.payload.fully_idle = Some(false);
    let server = reads(&native, summary(false));
    assert_eq!(
        antigravity::hook(&fixture.service, stop.clone()).await?,
        json!({})
    );
    server.join().unwrap();
    assert_eq!(
        detail(&fixture, &native, summary(false)).await["queued"][0]["text"],
        "later"
    );
    let server = reads(&native, summary(true));
    antigravity::hook(&fixture.service, pre).await?;
    server.join().unwrap();
    stop.payload.fully_idle = Some(true);
    let server = reads(&native, summary(false));
    let reply = antigravity::hook(&fixture.service, stop.clone()).await?;
    assert_eq!(reply["decision"], "continue");
    assert!(reply["reason"].as_str().unwrap().ends_with("later"));
    server.join().unwrap();
    assert_eq!(
        detail(&fixture, &native, summary(false)).await["queued"],
        json!([])
    );
    let server = reads(&native, summary(false));
    assert_eq!(
        antigravity::hook(&fixture.service, stop.clone()).await?,
        json!({})
    );
    server.join().unwrap();
    assert_eq!(
        api_request(&fixture, Method::POST, "/api/logout", json!({}))
            .await
            .0,
        StatusCode::OK
    );
    assert!(antigravity::hook(&fixture.service, stop).await.is_err());
    Ok(())
}

#[tokio::test]
async fn antigravity_tool_approval_expires_on_stop_reconnect_and_turn_change() -> anyhow::Result<()>
{
    use crate::HookKind;
    let Some(native) = Fixture::start()? else {
        return Ok(());
    };
    let mut active = state(true, "unused");
    active["trajectorySummaries"][CID]["waitingSteps"] = json!([]);
    active["trajectorySummaries"][CID]["lastUserInputStepIndex"] = json!(1);
    let (fixture, _) = connected(&native, active.clone()).await?;
    let mut payload = serde_json::to_value(event(&native, HookKind::PreInvocation)?)?;
    payload["hookEventName"] = json!("PreToolUse");
    payload["toolCall"] = json!({"name":"run_command","args":{"CommandLine":"fixture-command","secret":"never-forward"}});
    let tool = crate::HookEvent::parse(HookKind::PreToolUse, &serde_json::to_vec(&payload)?)?;
    let server = reads(&native, active.clone());
    assert_eq!(
        antigravity::hook(&fixture.service, tool.clone()).await?["decision"],
        "ask"
    );
    server.join().unwrap();
    let route = format!("{BASE}/access?sessionId={}", native.id);
    let options = api_request(&fixture, Method::GET, &route, Value::Null)
        .await
        .1;
    assert_eq!(options["mode"], "desktop");
    let mut request = json!({"id":Uuid::new_v4(),"sessionId":native.id,"accessRevision":options["accessRevision"],"mode":"auto-allow"});
    assert_eq!(
        post(&fixture, "access", request.clone()).await.0,
        StatusCode::BAD_REQUEST
    );
    request["mode"] = json!("mobile-ask");
    for expected in [StatusCode::OK, StatusCode::CONFLICT] {
        let server = reads(&native, active.clone());
        assert_eq!(post(&fixture, "access", request.clone()).await.0, expected);
        server.join().unwrap();
    }
    for scenario in ["new-turn", "reconnect", "stop"] {
        let server = reads(&native, active.clone());
        let result = antigravity::hook(&fixture.service, tool.clone()).await?;
        server.join().unwrap();
        let ticket: Uuid = serde_json::from_value(result["wait"].clone())?;
        let page = detail(&fixture, &native, active.clone()).await;
        assert_eq!(
            page["session"]["requests"][0]["input"]["command"],
            "fixture-command"
        );
        assert!(!page.to_string().contains("never-forward"));
        let answer = json!({"id":Uuid::new_v4(),"sessionId":native.id,"requestId":page["session"]["requests"][0]["id"],"decision":"accept"});
        // The CLI keeps polling while the user reads the card. Exercise that
        // lease before answering so a slow detail read cannot stand in for a
        // change of turn, connection, or stop target.
        assert_eq!(
            antigravity::hook_result(&fixture.service, ticket).await?["wait"],
            json!(ticket)
        );
        for code in [StatusCode::OK, StatusCode::CONFLICT] {
            let server = reads(&native, active.clone());
            assert_eq!(post(&fixture, "respond", answer.clone()).await.0, code);
            server.join().unwrap();
        }
        if scenario == "new-turn" {
            let mut newer = active.clone();
            newer["trajectorySummaries"][CID]["lastUserInputStepIndex"] = json!(2);
            let server = reads(&native, newer);
            assert_eq!(
                antigravity::hook_result(&fixture.service, ticket).await?["decision"],
                "deny"
            );
            server.join().unwrap();
        } else if scenario == "reconnect" {
            let server = reads(&native, active.clone());
            let input = json!({"id":Uuid::new_v4(),"sessionId":native.id});
            assert_eq!(post(&fixture, "resume", input).await.0, StatusCode::OK);
            server.join().unwrap();
            let server = reads(&native, active.clone());
            assert_eq!(
                antigravity::hook(&fixture.service, tool.clone()).await?["decision"],
                "ask"
            );
            server.join().unwrap();
            let options = api_request(&fixture, Method::GET, &route, Value::Null)
                .await
                .1;
            request["accessRevision"] = options["accessRevision"].clone();
            request["id"] = json!(Uuid::new_v4());
            let server = reads(&native, active.clone());
            assert_eq!(
                post(&fixture, "access", request.clone()).await.0,
                StatusCode::OK
            );
            server.join().unwrap();
        } else {
            let mut stopped = false;
            let current = active.clone();
            let server = native.serve_requests(5, move |method, _| match method {
                "GetUserStatus" => models(),
                "GetAllCascadeTrajectories" if stopped => state(false, ""),
                "GetAllCascadeTrajectories" => current.clone(),
                "CancelCascadeInvocation" => {
                    stopped = true;
                    json!({})
                }
                _ => panic!("unexpected RPC"),
            })?;
            let stop = json!({"id":Uuid::new_v4(),"sessionId":native.id,"expectedTurnId":page["session"]["stopTarget"]["expectedTurnId"]});
            assert_eq!(post(&fixture, "stop", stop).await.0, StatusCode::OK);
            server.join().unwrap();
            let server = reads(&native, active.clone());
            assert_eq!(
                antigravity::hook(&fixture.service, tool.clone()).await?["decision"],
                "deny"
            );
            server.join().unwrap();
        }
        assert_eq!(
            antigravity::hook_result(&fixture.service, ticket).await?["decision"],
            "deny"
        );
    }
    Ok(())
}

#[tokio::test]
async fn antigravity_stop_reaches_native_tree_while_approval_is_in_flight() -> anyhow::Result<()> {
    let Some(native) = Fixture::start()? else {
        return Ok(());
    };
    let (fixture, page) = connected(&native, state(true, "command")).await?;
    let answer = json!({"id":Uuid::new_v4(),"sessionId":native.id,"requestId":page["session"]["requests"][0]["id"],"decision":"decline"});
    let stop = json!({"id":Uuid::new_v4(),"sessionId":native.id,"expectedTurnId":page["session"]["stopTarget"]["expectedTurnId"]});
    let (started, arrived) = tokio::sync::oneshot::channel();
    let mut started = Some(started);
    let (release, wait) = std::sync::mpsc::channel();
    let approval = native.serve_requests(3, move |method, _| match method {
        "GetUserStatus" => models(),
        "GetAllCascadeTrajectories" => state(true, "command"),
        "HandleCascadeUserInteraction" => {
            started.take().unwrap().send(()).unwrap();
            wait.recv_timeout(std::time::Duration::from_secs(8))
                .expect("the native tree stop must arrive while approval is pending");
            json!({})
        }
        _ => panic!("unexpected write"),
    })?;
    let cancel = async {
        arrived.await.unwrap();
        assert_eq!(
            post(&fixture, "respond", answer.clone()).await.0,
            StatusCode::CONFLICT
        );
        let mut cancelled = false;
        let mut stopped = false;
        let tree = native
            .serve_requests(8, move |method, body| match method {
                "GetUserStatus" => models(),
                "GetAllCascadeTrajectories" => state(!stopped, "command"),
                "CancelCascadeInvocation" => {
                    assert!(!cancelled);
                    cancelled = true;
                    assert_eq!(body["kill_background_tasks"], true);
                    json!({})
                }
                "ForceStopCascadeTree" => {
                    assert!(cancelled && !stopped);
                    assert_eq!(body, json!({"conversationId":CID}));
                    stopped = true;
                    // Prove the two native calls overlapped. The final idle
                    // check and receipt commit can finish after this reply.
                    release.send(()).unwrap();
                    json!({})
                }
                _ => panic!("unexpected RPC"),
            })
            .unwrap();
        let (code, body) = post(&fixture, "stop", stop).await;
        assert_eq!(code, StatusCode::OK, "{body}");
        tree.join().unwrap();
    };
    let (reply, ()) = tokio::join!(post(&fixture, "respond", answer.clone()), cancel);
    approval.join().unwrap();
    assert_eq!(reply.0, StatusCode::OK);
    Ok(())
}

#[tokio::test]
async fn antigravity_accounts_only_read_registered_sources_for_local_management()
-> anyhow::Result<()> {
    let Some(native) = Fixture::start()? else {
        return Ok(());
    };
    let mut fixture = api_fixture_with_native_home(tempfile::tempdir()?, None, Some(&native.home));
    let list = format!("{BASE}/accounts");
    let catalog = format!("{BASE}/account");
    let enable = json!({"provider":"antigravity","enabled":true});
    assert_eq!(
        raw_request(&fixture, Method::GET, &list, &[], false)
            .await
            .0,
        StatusCode::UNAUTHORIZED
    );
    assert_eq!(
        api_request(&fixture, Method::GET, &list, Value::Null)
            .await
            .0,
        StatusCode::FORBIDDEN
    );
    assert_eq!(
        api_request(&fixture, Method::POST, "/api/clients", enable.clone())
            .await
            .0,
        StatusCode::OK
    );
    Arc::get_mut(&mut fixture.service).unwrap().local_management = false;
    for path in [&list, &catalog] {
        assert_eq!(
            api_request(&fixture, Method::GET, path, Value::Null)
                .await
                .0,
            StatusCode::FORBIDDEN
        );
    }
    Arc::get_mut(&mut fixture.service).unwrap().local_management = true;
    for path in [
        format!("{list}?entry=cli"),
        format!("{catalog}?surface=app"),
        format!("{catalog}?refresh=1"),
    ] {
        assert_eq!(
            api_request(&fixture, Method::GET, &path, Value::Null)
                .await
                .0,
            StatusCode::BAD_REQUEST
        );
    }
    assert_eq!(
        post(&fixture, "accounts", json!({"action":"switch"}))
            .await
            .0,
        StatusCode::METHOD_NOT_ALLOWED
    );
    let server = native.serve(false)?;
    let (code, accounts) = api_request(&fixture, Method::GET, &list, Value::Null).await;
    assert_eq!(code, StatusCode::OK);
    server.join().unwrap();
    assert_eq!(accounts["accounts"][0]["surface"], "app");
    assert_eq!(accounts["canSwitch"], false);
    assert!(!accounts.to_string().contains("never-export"));
    let server = native.serve_requests(3, |method, body| match method {
        "GetUserStatus" => json!({"userStatus":{"email":"private@example.invalid","cascadeModelConfigData":{"clientModelConfigs":[
            {"modelId":"fixture-model","label":"Fixture Model","modelOrAlias":{"model":"MODEL_FIXTURE"}}]}}}),
        "RetrieveUserQuotaSummary" => {
            assert_eq!(body["forceRefresh"], true);
            json!({"response":{"groups":[{"displayName":"Fixture Model", "buckets":[{"window":"5h","remainingFraction":0.25}]}]}})
        }
        _ => panic!("unexpected account operation"),
    })?;
    let (code, info) = api_request(
        &fixture,
        Method::GET,
        &format!("{catalog}?refresh=true"),
        Value::Null,
    )
    .await;
    assert_eq!(code, StatusCode::OK);
    server.join().unwrap();
    assert_eq!(info["cache"]["identity"], accounts["modelCatalogIdentity"]);
    assert_eq!(info["groups"].as_array().unwrap().len(), 1);
    assert_eq!(
        info["groups"][0]["models"][0]["quotaWindows"][0]["remainingPercent"],
        25.0
    );
    assert!(!info.to_string().contains("private@"));
    let server = native.serve(false)?;
    let (_, cached) = api_request(&fixture, Method::GET, &catalog, Value::Null).await;
    server.join().unwrap();
    assert_eq!(cached["groups"], info["groups"]);
    let other = native.home.join(".gemini/antigravity-ide");
    std::fs::create_dir(&other)?;
    std::fs::write(other.join("conversation_summaries.db"), [])?;
    assert_eq!(
        api_request(&fixture, Method::GET, &list, Value::Null)
            .await
            .0,
        StatusCode::FORBIDDEN
    );
    Ok(())
}

#[tokio::test]
async fn antigravity_uploads_require_csrf_and_expire_on_reconnect() -> anyhow::Result<()> {
    let Some(native) = Fixture::start()? else {
        return Ok(());
    };
    let idle = state(false, "");
    let (fixture, page) = connected(&native, idle.clone()).await?;
    assert_eq!(page["capabilities"]["attachments"], true);
    assert_eq!(page["capabilities"]["projectReferences"], false);
    let id = Uuid::new_v4();
    let upload = format!(
        "{BASE}/uploads?sessionId={}&id={id}&name=fixture.png",
        native.id
    );
    let preview = format!("{BASE}/uploads/{id}/preview?sessionId={}", native.id);
    let image = b"\x89PNG\r\n\x1a\nfixture";
    let request = |login: bool, csrf: bool| {
        let mut builder = Request::builder()
            .method(Method::POST)
            .uri(&upload)
            .header("host", "127.0.0.1:18765")
            .header("origin", "http://127.0.0.1:18765")
            .header("content-type", "application/octet-stream");
        if login {
            builder = builder.header("cookie", &fixture.cookie);
        }
        if csrf {
            builder = builder.header("x-csrf-token", &fixture.csrf);
        }
        router(fixture.service.clone()).oneshot(builder.body(Body::from(&image[..])).unwrap())
    };
    assert_eq!(
        request(false, false).await?.status(),
        StatusCode::UNAUTHORIZED
    );
    assert_eq!(request(true, false).await?.status(), StatusCode::FORBIDDEN);
    let server = native.serve_requests(4, |method, _| {
        assert_eq!(method, "GetUserStatus");
        models()
    })?;
    assert_eq!(request(true, true).await?.status(), StatusCode::OK);
    let (code, headers, bytes) = raw_request(&fixture, Method::GET, &preview, &[], true).await;
    assert_eq!(code, StatusCode::OK);
    assert_eq!(headers["cache-control"], "no-store");
    assert_eq!(bytes.as_ref(), image);
    server.join().unwrap();

    let mut message = page["session"]["sendTarget"].clone();
    message["id"] = json!(Uuid::new_v4());
    message["sessionId"] = json!(native.id);
    message["text"] = json!("");
    message["attachments"] = json!([id]);
    for mode in ["queue", "steer"] {
        message["mode"] = json!(mode);
        assert_eq!(
            post(&fixture, "send", message.clone()).await.0,
            StatusCode::BAD_REQUEST
        );
    }
    let server = reads(&native, idle.clone());
    let resume = json!({"sessionId":native.id,"id":Uuid::new_v4()});
    assert_eq!(post(&fixture, "resume", resume).await.0, StatusCode::OK);
    server.join().unwrap();
    let server = native.serve_requests(2, |method, _| {
        assert_eq!(method, "GetUserStatus");
        models()
    })?;
    assert_eq!(
        raw_request(&fixture, Method::GET, &preview, &[], true)
            .await
            .0,
        StatusCode::BAD_REQUEST
    );
    server.join().unwrap();
    let current = detail(&fixture, &native, idle.clone()).await;
    message["mode"] = json!("send");
    message["expectedTurnId"] = current["session"]["sendTarget"]["expectedTurnId"].clone();
    message["modelRevision"] = current["session"]["sendTarget"]["modelRevision"].clone();
    let server = reads(&native, idle);
    assert_eq!(
        post(&fixture, "send", message).await.0,
        StatusCode::CONFLICT
    );
    server.join().unwrap();
    Ok(())
}

#[tokio::test]
async fn antigravity_rechecks_the_bound_project_after_the_final_native_read() -> anyhow::Result<()>
{
    let Some(native) = Fixture::start()? else {
        return Ok(());
    };
    let project = native.home.join("bound-project");
    std::fs::create_dir(&project)?;
    std::fs::write(project.join("report.md"), "original")?;
    let uri = url::Url::from_directory_path(&project).unwrap();
    rusqlite::Connection::open(
        native
            .home
            .join(".gemini/antigravity/conversation_summaries.db"),
    )?
    .execute(
        "UPDATE conversation_summaries SET workspace_uris=?1",
        [json!([uri.as_str()]).to_string()],
    )?;
    let (fixture, page) = connected(&native, state(false, "")).await?;
    assert_eq!(page["session"]["access"]["workspaceScope"], "project");
    assert_eq!(page["capabilities"]["projectReferences"], true);
    let info = format!(
        "{BASE}/workspace/info?sessionId={}&path=report.md&scope=project",
        native.id
    );
    let (status, entry) = api_request(&fixture, Method::GET, &info, Value::Null).await;
    assert_eq!(status, StatusCode::OK);
    let mut message = page["session"]["sendTarget"].clone();
    message["id"] = json!(Uuid::new_v4());
    message["sessionId"] = json!(native.id);
    message["mode"] = json!("send");
    message["text"] = json!("");
    message["references"] = json!([{"path":"report.md", "absolutePath":entry["absolutePath"]}]);
    let mut read = 0;
    let server = native.serve_requests(4, move |method, _| match method {
        "GetUserStatus" => models(),
        "GetAllCascadeTrajectories" => {
            read += 1;
            if read == 2 {
                std::fs::rename(&project, project.with_file_name("previous-project")).unwrap();
                std::fs::create_dir(&project).unwrap();
                std::fs::write(project.join("report.md"), "replaced").unwrap();
            }
            state(false, "")
        }
        _ => panic!("unexpected write"),
    })?;
    assert_eq!(
        post(&fixture, "send", message).await.0,
        StatusCode::CONFLICT
    );
    server.join().unwrap();
    let refreshed = detail(&fixture, &native, state(false, "")).await;
    assert_eq!(refreshed["capabilities"]["projectReferences"], false);
    Ok(())
}

#[tokio::test]
async fn antigravity_send_checks_idle_model_and_receipt_before_dispatch() -> anyhow::Result<()> {
    let Some(native) = Fixture::start()? else {
        return Ok(());
    };
    let idle = state(false, "");
    let (fixture, page) = connected(&native, idle.clone()).await?;
    let message = |page: &Value| {
        json!({"id":Uuid::new_v4(),"sessionId":native.id,"text":"hello","mode":"send",
        "expectedTurnId":page["session"]["sendTarget"]["expectedTurnId"],"modelRevision":page["session"]["sendTarget"]["modelRevision"]})
    };
    assert_eq!(page["session"]["access"]["canSend"], true);
    assert_eq!(page["modelCatalogIdentity"], page["draftAccountIdentity"]);
    let db = rusqlite::Connection::open(
        native
            .home
            .join(".gemini/antigravity/conversation_summaries.db"),
    )?;
    for sql in [
        "UPDATE conversation_summaries SET not_fully_idle=NULL",
        "UPDATE conversation_summaries SET not_fully_idle=1",
        "UPDATE conversation_summaries SET not_fully_idle=0,status='UNKNOWN'",
    ] {
        db.execute_batch(sql)?;
        let server = reads(&native, idle.clone());
        assert_eq!(
            post(&fixture, "send", message(&page)).await.0,
            StatusCode::CONFLICT
        );
        server.join().unwrap();
    }
    db.execute_batch(
        "UPDATE conversation_summaries SET not_fully_idle=0,status='CASCADE_RUN_STATUS_IDLE'",
    )?;
    let settings = json!({"id":Uuid::new_v4(),"sessionId":native.id,"model":"gem","effort":"low","modelCatalogIdentity":page["modelCatalogIdentity"]});
    let server = native.serve_requests(1, |method, _| {
        assert_eq!(method, "GetUserStatus");
        models()
    })?;
    assert_eq!(post(&fixture, "settings", settings).await.0, StatusCode::OK);
    server.join().unwrap();
    let server = reads(&native, idle.clone());
    assert_eq!(
        post(&fixture, "send", message(&page)).await.0,
        StatusCode::CONFLICT
    );
    server.join().unwrap();
    let current = detail(&fixture, &native, idle.clone()).await;
    assert_eq!(current["session"]["model"], "gem");
    let send = message(&current);
    let mut forged = send.clone();
    forged["nativeModel"] = json!("MODEL_FORGED");
    assert!(post(&fixture, "send", forged).await.0.is_client_error());
    let mut reads_count = 0;
    let changed = native.serve_requests(5, move |method, _| match method {
        "GetUserStatus" => models(),
        "GetAllCascadeTrajectories" => {
            reads_count += 1;
            state(reads_count > 1, "new approval")
        }
        _ => panic!("state changed before dispatch"),
    })?;
    assert_eq!(
        post(&fixture, "send", send.clone()).await.0,
        StatusCode::CONFLICT
    );
    changed.join().unwrap();
    let unknown=native.serve_requests(6,|method,body|match method {
        "GetUserStatus"=>models(),
        "GetAllCascadeTrajectories"=>state(false,""),
        "SendUserCascadeMessage"=>{
            assert_eq!(body,json!({"cascade_id":CID,"items":[{"text":"hello"}],"cascade_config":{"planner_config":{"requested_model":{"model":"MODEL_LOW"}}}}));
            Value::Null
        }
        _=>panic!("unexpected RPC"),
    })?;
    assert_eq!(
        post(&fixture, "send", send.clone()).await.1["status"],
        "unknown"
    );
    unknown.join().unwrap();
    for retry in [send.clone(), message(&current)] {
        let server = native.serve_requests(3, |method, _| match method {
            "GetUserStatus" => models(),
            "GetAllCascadeTrajectories" => state(false, ""),
            _ => panic!("replayed send"),
        })?;
        let (code, body) = post(&fixture, "send", retry.clone()).await;
        assert_eq!(code, StatusCode::CONFLICT);
        if retry == send {
            assert_eq!(body["status"], "unknown");
        }
        server.join().unwrap();
    }
    Ok(())
}

#[tokio::test]
async fn antigravity_approvals_and_stop_are_bound_to_live_login_and_step() -> anyhow::Result<()> {
    let Some(native) = Fixture::start()? else {
        return Ok(());
    };
    let mut fixture = api_fixture_with_native_home(tempfile::tempdir()?, None, Some(&native.home));
    let enable = json!({"provider":"antigravity","enabled":true});
    let resume = json!({"sessionId":native.id,"id":Uuid::new_v4()});
    let detail = format!("{BASE}/detail?sessionId={}", native.id);
    let sync = format!("{BASE}/sync?sessionId={}&turnLimit=1", native.id);
    assert_eq!(
        post(&fixture, "resume", resume.clone()).await.0,
        StatusCode::FORBIDDEN
    );
    assert_eq!(
        api_request(&fixture, Method::POST, "/api/clients", enable.clone())
            .await
            .0,
        StatusCode::OK
    );
    let (code, saved) = api_request(&fixture, Method::GET, &detail, Value::Null).await;
    assert_eq!(code, StatusCode::OK, "{saved}");
    assert_eq!(saved["readOnly"], true);
    assert_eq!(saved["capabilities"]["resume"], true);
    assert_eq!(saved["session"]["access"]["canApprove"], false);
    let no_csrf = Request::builder()
        .method(Method::POST)
        .uri(format!("{BASE}/resume"))
        .header("host", "127.0.0.1:18765")
        .header("origin", "http://127.0.0.1:18765")
        .header("cookie", &fixture.cookie)
        .header("content-type", "application/json")
        .body(Body::from(resume.to_string()))?;
    assert_eq!(
        router(fixture.service.clone())
            .oneshot(no_csrf)
            .await
            .unwrap()
            .status(),
        StatusCode::FORBIDDEN
    );
    let waiting = state(true, "fixture-command");
    let server = reads(&native, waiting.clone());
    let (status, result) = post(&fixture, "resume", resume.clone()).await;
    assert_eq!(status, StatusCode::OK, "{result}");
    assert_eq!(result["status"], "ready");
    server.join().unwrap();
    let server = reads(&native, waiting.clone());
    let (status, page) = api_request(&fixture, Method::GET, &sync, Value::Null).await;
    assert_eq!(status, StatusCode::OK, "{page}");
    assert_eq!(page["connected"], true);
    assert_eq!(page["readOnly"], false);
    assert_eq!(page["capabilities"]["send"], false);
    assert_eq!(page["session"]["access"]["canApprove"], true);
    assert!(!page.to_string().contains("hidden"));
    let card = &page["session"]["requests"][0];
    assert_eq!(card["input"]["command"], "fixture-command");
    server.join().unwrap();
    let reply = json!({"sessionId":native.id,"id":Uuid::new_v4(),"requestId":card["id"],"decision":"accept"});
    let server = reads(&native, state(true, "changed-command"));
    assert_eq!(
        post(&fixture, "respond", reply.clone()).await.0,
        StatusCode::CONFLICT
    );
    server.join().unwrap();
    let server = reads(&native, state(false, ""));
    assert_eq!(
        post(&fixture, "respond", reply.clone()).await.0,
        StatusCode::CONFLICT
    );
    server.join().unwrap();
    let (other, csrf) = fixture
        .service
        .auth
        .create(
            &HeaderMap::new(),
            fixture.service.profile.session_hours,
            IpAddr::V4(std::net::Ipv4Addr::LOCALHOST),
            LoginProof::VerifiedPassword,
        )
        .unwrap();
    let previous = std::mem::replace(&mut fixture.cookie, other.split(';').next().unwrap().into());
    let old_csrf = std::mem::replace(&mut fixture.csrf, csrf);
    assert_eq!(
        post(&fixture, "respond", reply.clone()).await.0,
        StatusCode::FORBIDDEN
    );
    fixture.cookie = previous;
    fixture.csrf = old_csrf;
    let server=native.serve_requests(3,|method,body|match method {
        "GetUserStatus"=>json!({"userStatus":{"userId":"synthetic"}}),
        "GetAllCascadeTrajectories"=>state(true,"fixture-command"),
        "HandleCascadeUserInteraction"=>{
            assert_eq!(body,json!({"cascadeId":CID,"interaction":{"trajectoryId":"native-trajectory","stepIndex":2,"runCommand":{"confirm":true,"proposedCommandLine":"fixture-command","submittedCommandLine":"fixture-command"}}}));
            Value::Null // Unknown outcome: the native service closed without an acknowledgement.
        },
        _=>panic!("unexpected RPC"),
    })?;
    let (status, value) = post(&fixture, "respond", reply.clone()).await;
    assert_eq!(status, StatusCode::CONFLICT);
    assert_eq!(value["status"], "unknown");
    server.join().unwrap();
    let server = reads(&native, waiting.clone());
    assert_eq!(
        post(&fixture, "respond", reply.clone()).await.1["status"],
        "unknown"
    );
    server.join().unwrap();
    let stop = json!({"sessionId":native.id,"id":Uuid::new_v4(),"expectedTurnId":page["session"]["stopTarget"]["expectedTurnId"]});
    let mut stopped = false;
    let server = native.serve_requests(5, move |method, body| match method {
        "GetUserStatus" => json!({"userStatus":{"userId":"synthetic"}}),
        "GetAllCascadeTrajectories" => state(!stopped, "fixture-command"),
        "CancelCascadeInvocation" => {
            assert_eq!(body, json!({"cascade_id":CID,"kill_background_tasks":true}));
            stopped = true;
            json!({})
        }
        _ => panic!("unexpected RPC"),
    })?;
    let (status, result) = post(&fixture, "stop", stop).await;
    assert_eq!(status, StatusCode::OK, "{result}");
    assert_eq!(result["status"], "accepted");
    server.join().unwrap();
    for enabled in [false, true] {
        assert_eq!(
            api_request(
                &fixture,
                Method::POST,
                "/api/clients",
                json!({"provider":"antigravity","enabled":enabled})
            )
            .await
            .0,
            StatusCode::OK
        );
    }
    assert_eq!(
        post(&fixture, "respond", reply).await.0,
        StatusCode::FORBIDDEN
    );
    Ok(())
}
