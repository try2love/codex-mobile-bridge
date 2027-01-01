use super::*;

const ROOT: &str = "CORTEX_TRAJECTORY_TYPE_CASCADE";
const CHILD: &str = "CORTEX_TRAJECTORY_TYPE_SIDE_QUESTION";

fn app_project(native: &Fixture) -> anyhow::Result<Value> {
    let project = native.home.join("side-project");
    std::fs::create_dir(&project)?;
    let uri = url::Url::from_directory_path(&project).unwrap();
    let uris = json!([uri.as_str()]);
    rusqlite::Connection::open(native.home.join(".gemini/antigravity/conversation_summaries.db"))?
        .execute(
            "UPDATE conversation_summaries SET workspace_uris=?1,source='CORTEX_TRAJECTORY_SOURCE_CASCADE_CLIENT'",
            [uris.to_string()],
        )?;
    let mut summary = state(false, "");
    let root = &mut summary["trajectorySummaries"][CID];
    root["trajectoryType"] = json!(ROOT);
    root["trajectoryMetadata"] = json!({"workspaceUris":uris});
    Ok(summary)
}

pub(super) fn add_child(summary: &mut Value, child: &str) {
    let rows = &mut summary["trajectorySummaries"];
    let uris = rows[CID]["trajectoryMetadata"]["workspaceUris"].clone();
    rows[CID]["annotations"] =
        json!({"sideQuestionCascadeIds":[child],"sideQuestionTitles":{(child):"Side question"}});
    rows[child] = json!({"trajectoryId":"side-trajectory","trajectoryType":CHILD,"status":"CASCADE_RUN_STATUS_IDLE",
        "stepCount":1,"trajectoryMetadata":{"parentConversationId":CID,"rootConversationId":CID,"workspaceUris":uris}});
}

#[tokio::test]
async fn antigravity_side_question_uses_a_separate_native_target_and_one_receipt()
-> anyhow::Result<()> {
    let Some(native) = Fixture::start()? else {
        return Ok(());
    };
    let mut summary = app_project(&native)?;
    let (fixture, page) = connected(&native, summary.clone()).await?;
    assert_eq!(page["capabilities"]["sideChat"], true, "{page}");
    let request = json!({"id":Uuid::new_v4(),"sessionId":native.id,"text":"Ask separately",
        "expectedState":page["session"]["sideChatTarget"]});
    let mut live = summary.clone();
    let mut child = String::new();
    let (sent, received) = std::sync::mpsc::channel();
    let server = native.serve_requests(11, move |method, body| match method {
        "GetUserStatus" => models(),
        "GetAllCascadeTrajectories" => live.clone(),
        "StartCascade" => {
            assert!(child.is_empty());
            child = body["cascadeId"].as_str().unwrap().to_owned();
            assert_ne!(child, CID);
            assert_eq!(body["baseTrajectoryIdentifier"],json!({"cascadeId":CID}));
            assert_eq!(body["trajectoryType"],CHILD);
            json!({"cascadeId":child,"workspaceUris":live["trajectorySummaries"][CID]["trajectoryMetadata"]["workspaceUris"]})
        }
        "GetCascadeTrajectory" => {
            assert_eq!(body["cascadeId"],child);
            json!({"trajectory":{"cascadeId":child,"trajectoryType":CHILD,
                "metadata":live["trajectorySummaries"][CID]["trajectoryMetadata"],
                "parentReferences":[{"trajectoryType":ROOT,"conversationId":CID}]}})
        }
        "SendUserCascadeMessage" => {
            assert_eq!(body,json!({"cascadeId":child,"items":[{"text":"Ask separately"}]}));
            add_child(&mut live, &child);
            sent.send(child.clone()).unwrap();
            json!({})
        }
        _ => panic!("unexpected RPC {method}"),
    })?;
    let (status, receipt) = post(&fixture, "create-side-chat", request.clone()).await;
    assert_eq!(status, StatusCode::OK, "{receipt}");
    server.join().unwrap();
    let child = received.recv()?;
    let session = receipt["sessionId"].as_str().unwrap();
    assert_ne!(session, child);
    assert_ne!(session, native.id);
    add_child(&mut summary, &child);
    let server = reads(&native, summary.clone());
    assert_eq!(post(&fixture, "create-side-chat", request).await.1, receipt);
    server.join().unwrap();
    let server = reads(&native, summary.clone());
    let directory = format!("{BASE}/side-chat?sessionId={}", native.id);
    let (status, listing) = api_request(&fixture, Method::GET, &directory, Value::Null).await;
    assert_eq!(status, StatusCode::OK, "{listing}");
    server.join().unwrap();
    assert_eq!(
        listing["chats"],
        json!([{"host":"local","id":session,"title":"Side question"}])
    );

    // App side chats have a transcript before they have a SQLite row.
    let logs = native
        .home
        .join(".gemini/antigravity/brain")
        .join(&child)
        .join(".system_generated/logs");
    std::fs::create_dir_all(&logs)?;
    std::fs::write(
        logs.join("transcript.jsonl"),
        json!({"type":"USER_INPUT","content":"Ask separately"}).to_string(),
    )?;
    let route = format!("{BASE}/detail?sessionId={session}");
    let (_, detached) = api_request(&fixture, Method::GET, &route, Value::Null).await;
    assert_eq!(
        detached["session"]["sideChatParent"]["id"], native.id,
        "{detached}"
    );
    assert_eq!(detached["readOnly"], true);
    let server = reads(&native, summary.clone());
    let resume = json!({"id":Uuid::new_v4(),"sessionId":session});
    assert_eq!(post(&fixture, "resume", resume).await.0, StatusCode::OK);
    server.join().unwrap();
    let server = reads(&native, summary.clone());
    let (_, page) = api_request(&fixture, Method::GET, &route, Value::Null).await;
    assert_eq!(page["capabilities"]["send"], true, "{page}");
    assert_ne!(page["capabilities"]["sideChat"], true);
    server.join().unwrap();
    let mut next = page["session"]["sendTarget"].clone();
    next["id"] = json!(Uuid::new_v4());
    next["sessionId"] = json!(session);
    next["text"] = json!("Follow up");
    next["mode"] = json!("send");
    let live = summary.clone();
    let target = child.clone();
    let server = native.serve_requests(5, move |method, body| match method {
        "GetUserStatus" => models(),
        "GetAllCascadeTrajectories" => live.clone(),
        "SendUserCascadeMessage" => {
            assert_eq!(body["cascade_id"], target);
            json!({})
        }
        _ => panic!("unexpected RPC {method}"),
    })?;
    let (status, reply) = post(&fixture, "send", next.clone()).await;
    assert_eq!(status, StatusCode::OK, "{reply}");
    server.join().unwrap();
    summary["trajectorySummaries"][&child]["trajectoryMetadata"]["parentConversationId"] =
        json!(Uuid::new_v4());
    let server = reads(&native, summary);
    next["id"] = json!(Uuid::new_v4());
    assert_eq!(post(&fixture, "send", next).await.0, StatusCode::CONFLICT);
    server.join().unwrap();
    Ok(())
}

#[tokio::test]
async fn antigravity_side_question_rejects_stale_turn_and_never_recreates_an_uncertain_child()
-> anyhow::Result<()> {
    let Some(native) = Fixture::start()? else {
        return Ok(());
    };
    let summary = app_project(&native)?;
    let (fixture, page) = connected(&native, summary.clone()).await?;
    let mut request = json!({"id":Uuid::new_v4(),"sessionId":native.id,"text":"Ask separately",
        "expectedState":page["session"]["sideChatTarget"]});
    let mut changed = summary.clone();
    changed["trajectorySummaries"][CID]["stepCount"] = json!(4);
    let server = reads(&native, changed);
    assert_eq!(
        post(&fixture, "create-side-chat", request.clone()).await.0,
        StatusCode::CONFLICT
    );
    server.join().unwrap();
    let live = summary.clone();
    let server = native.serve_requests(5, move |method, body| match method {
        "GetUserStatus" => models(),
        "GetAllCascadeTrajectories" => live.clone(),
        "StartCascade" => {
            json!({"cascadeId":body["cascadeId"],"workspaceUris":["file:///other-workspace"],
            "projectEnvInfo":live["trajectorySummaries"][CID]["trajectoryMetadata"]})
        }
        _ => panic!("unexpected RPC {method}"),
    })?;
    let (status, receipt) = post(&fixture, "create-side-chat", request.clone()).await;
    assert_eq!(status, StatusCode::CONFLICT);
    assert_eq!(receipt["status"], "unknown", "{receipt}");
    server.join().unwrap();
    for _ in 0..2 {
        let server = reads(&native, summary.clone());
        assert_eq!(
            post(&fixture, "create-side-chat", request.clone()).await.1["status"],
            "unknown"
        );
        server.join().unwrap();
        request["id"] = json!(Uuid::new_v4());
    }
    Ok(())
}
