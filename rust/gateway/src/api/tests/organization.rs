use super::transfer_browser::{seed_antigravity, seed_claude, seed_zcode};
use super::*;

#[tokio::test]
async fn sidebar_labels_and_pins_survive_refresh_without_crossing_provider_or_opening_a_writer() {
    let fixture = api_fixture(None);
    let root = fixture._temp.path();
    let cwd = root.join("project");
    std::fs::create_dir(&cwd).unwrap();
    let transcript = seed_claude(fixture.service.claude.profile_dir(), &cwd).unwrap();
    let original = std::fs::read(&transcript).unwrap();
    seed_antigravity(root, &cwd).unwrap();
    seed_zcode(root, &cwd).unwrap();
    let main = "12345678-1234-4234-9234-123456789012";
    let agent = Uuid::new_v5(
        &Uuid::NAMESPACE_URL,
        format!("antigravity:app:{main}").as_bytes(),
    );
    let claude = format!(
        "claude:fixture:{}",
        transcript.file_stem().unwrap().to_str().unwrap()
    );
    for (provider, id) in [
        ("claude", claude),
        ("zcode", main.to_owned()),
        ("antigravity", agent.to_string()),
    ] {
        let base = format!("/api/desktop-sessions/{provider}");
        let read = |path: &str| format!("{base}/{path}?sessionId={id}");
        if provider != "claude" {
            let (_, result) = api_request(
                &fixture,
                Method::POST,
                "/api/clients",
                json!({"provider":provider,"enabled":true}),
            )
            .await;
            assert!(result.get("error").is_none(), "{result}");
        }
        let uri = read("organization");
        let (status, panel) = api_request(&fixture, Method::GET, &uri, Value::Null).await;
        assert_eq!(status, StatusCode::OK, "{provider}: {panel}");
        assert_eq!(panel["scope"], "bridge");
        assert_eq!(panel["projects"], json!([]));
        let revision = &panel["organizationRevision"];
        let project = format!("{provider} work");
        let create = json!({"sessionId":id,"id":Uuid::new_v4(),"kind":"create-project","title":project,"expectedState":revision});
        let write = format!("{base}/organization");
        let (status, result) = api_request(&fixture, Method::POST, &write, create.clone()).await;
        assert_eq!(status, StatusCode::OK, "{result}");
        let target = result["projectId"].clone();
        assert!(target.is_string());
        let pin = json!({"sessionId":id,"clientId":Uuid::new_v4(),"revision":1,"pinned":true});
        assert_eq!(
            api_request(&fixture, Method::POST, &format!("{base}/pin"), pin)
                .await
                .0,
            StatusCode::OK
        );
        for url in [format!("{base}/list"), read("detail"), read("sync")] {
            let (status, value) = api_request(&fixture, Method::GET, &url, Value::Null).await;
            assert_eq!(status, StatusCode::OK, "{url} {}", value["error"]);
            let row = if let Some(rows) = value["sessions"].as_array() {
                rows.iter().find(|s| s["id"] == id).unwrap()
            } else {
                &value["session"]
            };
            assert_eq!(row["projectId"], target, "{url}");
            assert_eq!(row["projectName"], project);
            assert_eq!(row["bridgePinned"], true);
            assert_ne!(row["capabilities"]["send"], true);
        }
        let mut remove = json!({"sessionId":id, "id":Uuid::new_v4(),"kind":"project","expectedId":target,"expectedState":revision});
        assert_eq!(
            api_request(&fixture, Method::POST, &write, remove.clone())
                .await
                .0,
            StatusCode::BAD_REQUEST
        );
        remove["targetId"] = Value::Null;
        let mut stale = remove.clone();
        stale["expectedId"] = Value::Null;
        assert_eq!(
            api_request(&fixture, Method::POST, &write, stale).await.0,
            StatusCode::CONFLICT
        );
        assert_eq!(
            api_request(&fixture, Method::POST, &write, remove).await.0,
            StatusCode::OK
        );
        let (_, replay) = api_request(&fixture, Method::POST, &write, create).await;
        assert_eq!(replay["projects"].as_array().unwrap().len(), 1);
        assert!(replay["projectId"].is_null());
    }
    assert_eq!(std::fs::read(transcript).unwrap(), original);
    assert!(fixture.fake.state.lock().unwrap().methods.is_empty());
}
