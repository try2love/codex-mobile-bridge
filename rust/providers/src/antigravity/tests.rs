use super::*;
use std::io::Write;
const CID: &str = "12345678-1234-4234-9234-123456789012";
fn seed(home: &Path, folder: &str, project: &Path) -> Result<PathBuf> {
    let base = home.join(".gemini").join(folder);
    let logs = base.join(format!("brain/{CID}/.system_generated/logs"));
    fs::create_dir_all(&logs)?;
    let db = Connection::open(base.join(DATABASE))?;
    db.execute_batch("CREATE TABLE conversation_summaries(conversation_id,title,preview,last_modified_time,workspace_uris,source,step_count,nesting_depth,parent_conversation_id);
        CREATE TABLE conversations_fts(conversation_id,archived);
        INSERT INTO conversation_summaries VALUES ('22345678-1234-4234-9234-123456789012','private-child','',1,'','',0,1,NULL);
        INSERT INTO conversation_summaries VALUES ('32345678-1234-4234-9234-123456789012','private-parent','',1,'','',0,0,'parent');
        INSERT INTO conversation_summaries VALUES ('../../secret','private-invalid','',1,'','',0,0,NULL);")?;
    let uri = url::Url::from_directory_path(project).unwrap().to_string();
    db.execute("INSERT INTO conversation_summaries VALUES (?1,?2,'private-preview','2026-12-24T10:30:02.123456789+02:00',?3,'CORTEX_TRAJECTORY_SOURCE_CLI',2,0,NULL)",
        rusqlite::params![CID,folder,json!([uri]).to_string()])?;
    fs::write(
        logs.join("transcript.jsonl"),
        format!(
            "{}\n{}\n",
            json!({"step_index":0,"type":"USER_INPUT","content":"<USER_REQUEST>question</USER_REQUEST><ADDITIONAL_METADATA>private-context</ADDITIONAL_METADATA>"}),
            json!({"step_index":1,"type":"PLANNER_RESPONSE","content":folder,"thinking":"private-thinking","created_at":"2026-12-24T08:30:02.123Z"})
        ),
    )?;
    Ok(base)
}

#[test]
fn native_clock_requires_the_current_input_and_matching_final_step() -> Result<()> {
    let tmp = tempfile::tempdir()?;
    let root = seed(tmp.path(), "antigravity", tmp.path())?;
    let store = Store::new(tmp.path());
    let id = gateway_id("app", CID);
    assert!(store.page(&id, None, 1)?.completion.is_none());
    let db = Connection::open(root.join(DATABASE))?;
    db.execute_batch("ALTER TABLE conversation_summaries ADD COLUMN last_user_input_time;
        ALTER TABLE conversation_summaries ADD COLUMN last_user_input_step_index;
        UPDATE conversation_summaries SET last_user_input_step_index=0,last_user_input_time='2026-12-24T08:30:01Z'")?;
    let mut page = store.page(&id, None, 1)?;
    let probe = page.completion.unwrap();
    let start = timestamp("2026-12-24T08:30:01Z").unwrap();
    assert_eq!(page.messages[0]["turnStartedAt"], start);
    assert!(page.messages[0].get("turnCompletedAt").is_none());
    let reply = json!({"steps":[{"type":"CORTEX_STEP_TYPE_PLANNER_RESPONSE","status":"CORTEX_STEP_STATUS_DONE",
        "metadata":{"createdAt":"2026-12-24T08:30:02.123456789Z","completedAt":"2026-12-24T08:30:08Z",
            "sourceTrajectoryStepInfo":{"stepIndex":1}}}]});
    assert_eq!(probe.completed_at(&reply), Some(start + 7000));
    let prior = store.page(&id, page.before.as_deref(), 1)?;
    assert!(prior.completion.is_none());
    assert_eq!(prior.messages[0]["turnStartedAt"], start);
    probe.apply(&mut page.messages, start + 7000);
    assert_eq!(page.messages[0]["turnCompletedAt"], start + 7000);
    for (path, replacement) in [
        (
            "/steps/0/metadata/sourceTrajectoryStepInfo/stepIndex",
            json!(2),
        ),
        ("/steps/0/status", json!("CORTEX_STEP_STATUS_ERROR")),
        ("/steps/0/type", json!("CORTEX_STEP_TYPE_USER_INPUT")),
        ("/steps/0/metadata/createdAt", json!("2026-12-24T08:30:03Z")),
        (
            "/steps/0/metadata/completedAt",
            json!("2026-12-24T08:30:00Z"),
        ),
    ] {
        let mut stale = reply.clone();
        *stale.pointer_mut(path).unwrap() = replacement;
        assert_eq!(probe.completed_at(&stale), None);
    }
    for index in [-1, 2, i64::MAX] {
        db.execute(
            "UPDATE conversation_summaries SET last_user_input_step_index=?1",
            [index],
        )?;
        let page = store.page(&id, None, 1)?;
        assert!(page.session.get("lastUserInputStepIndex").is_none());
        assert!(page.completion.is_none());
    }
    db.execute_batch("UPDATE conversation_summaries SET last_user_input_step_index=1")?;
    assert!(store.page(&id, None, 1)?.completion.is_none());
    db.execute_batch(
        "UPDATE conversation_summaries SET last_user_input_step_index=0,step_count=3",
    )?;
    assert!(store.page(&id, None, 1)?.completion.is_none());
    db.execute_batch("UPDATE conversation_summaries SET step_count=2")?;
    let path = root.join(transcript::path(CID));
    let original = fs::read_to_string(&path)?;
    for index in [0, 1] {
        let mut lines = original
            .lines()
            .map(serde_json::from_str::<Value>)
            .collect::<Result<Vec<_>, _>>()?;
        lines[index].as_object_mut().unwrap().remove("step_index");
        fs::write(&path, format!("{}\n{}\n", lines[0], lines[1]))?;
        let legacy = store.page(&id, None, 2)?;
        assert_eq!(legacy.messages.len(), 2);
        assert!(legacy.completion.is_none());
    }
    Ok(())
}

#[test]
fn directory_owns_uuid_even_when_app_backend_is_cli() -> Result<()> {
    let tmp = tempfile::tempdir()?;
    let project = tmp.path().join("project 目录");
    fs::create_dir(&project)?;
    let store = Store::new(tmp.path());
    assert!(!store.configured());
    assert!(store.identity().is_err());
    for (_, _, folder) in SURFACES {
        seed(tmp.path(), folder, &project)?;
    }
    let sessions = store.list()?;
    assert_eq!(sessions.len(), 3);
    for (key, _, folder) in SURFACES {
        let id = Uuid::new_v5(
            &Uuid::NAMESPACE_URL,
            format!("antigravity:{key}:{CID}").as_bytes(),
        )
        .to_string();
        let page = store.page(&id, None, 100)?;
        assert_eq!(page.session["surfaceDirKey"], key);
        assert_eq!(
            page.session["backend"],
            if key == "ide" { "ide" } else { "cli" }
        );
        assert_eq!(page.messages[0]["text"], "question");
        assert_eq!(page.messages[1]["text"], folder);
        assert_eq!(page.messages[1]["timestamp"], page.session["updatedAt"]);
        assert!(page.messages[1]["timestamp"].is_i64());
        assert!(!json!(page.messages).to_string().contains("private-"));
        assert_eq!(store.project(&id)?, project.canonicalize()?);
    }
    assert!(store.page(CID, None, 1).is_err());
    let management = store.management()?.to_string();
    assert!(
        !management.contains("private-")
            && !management.contains("cwd")
            && !management.contains(CID)
    );
    Ok(())
}

#[test]
fn native_images_follow_reconciled_steps_and_current_file_boundaries() -> Result<()> {
    let tmp = tempfile::tempdir()?;
    let project = tmp.path().join("project 目录");
    fs::create_dir(&project)?;
    let surface = seed(tmp.path(), "antigravity", &project)?;
    let store = Store::new(tmp.path());
    let id = store.list()?[0]["id"].as_str().unwrap().to_owned();
    let session = surface.join("brain").join(CID);
    let output = session.join("output 图片.png");
    let prompt = project.join("prompt.png");
    let outside = tmp.path().join("private-outside.png");
    for path in [&output, &prompt, &outside] {
        fs::write(path, b"\x89PNG\r\n\x1a\n")?;
    }
    let compact = surface.join(transcript::path(CID));
    let full = compact.with_file_name("transcript_full.jsonl");
    let media = |file: &Path| json!({"uri":url::Url::from_file_path(file).unwrap().as_str(),"mime_type":"image/png"});
    let mut log = fs::File::create(&compact)?;
    writeln!(
        log,
        "{}",
        json!({"step_index":0,"type":"USER_INPUT","media":[media(&outside),media(&prompt),{"uri":"https://example.invalid/private-external.png","mime_type":"image/png"}]})
    )?;
    writeln!(
        log,
        "{}",
        json!({"step_index":1,"type":"PLANNER_RESPONSE","tool_calls":[{"name":"render"}]})
    )?;
    writeln!(
        log,
        "{}",
        json!({"step_index":2,"type":"TOOL_RESPONSE","content":"...","truncated_fields":["content","media"]})
    )?;
    writeln!(
        log,
        "{}",
        json!({"step_index":3,"type":"PLANNER_RESPONSE","media":[media(&output)]})
    )?;
    let mut long = fs::File::create(&full)?;
    writeln!(
        long,
        "{}",
        json!({"step_index":2,"type":"TOOL_RESPONSE","content":"private-old","media":[media(&prompt)]})
    )?;
    writeln!(
        long,
        "{}",
        json!({"step_index":2,"type":"TOOL_RESPONSE","content":"rendered","media":[media(&output)]})
    )?;

    let page = store.page(&id, None, 100)?;
    assert_eq!(page.messages.len(), 3);
    assert_eq!(page.images.len(), 3);
    assert_eq!(page.messages[0]["attachments"][0]["name"], "prompt.png");
    assert_eq!(page.messages[1]["text"], "render\n\nrendered");
    assert_eq!(
        page.messages[2]["attachments"][0]["name"],
        "output 图片.png"
    );
    let wire = json!(page.messages).to_string();
    assert!(!wire.contains("private-") && !wire.contains("file://") && !wire.contains(CID));
    let (key, source) = &page.images[0];
    assert!(store.history_image(&id, key, source, false).is_err());
    assert_eq!(
        store.history_image(&id, key, source, true)?.1,
        fs::read(prompt)?
    );
    let (key, source) = &page.images[1];
    assert_eq!(
        store.history_image(&id, key, source, false)?.1,
        fs::read(&output)?
    );
    assert!(
        store
            .history_image(&id, &page.images[2].0, source, true)
            .is_err()
    );
    #[cfg(unix)]
    {
        fs::remove_file(&output)?;
        std::os::unix::fs::symlink(&outside, &output)?;
        assert!(store.history_image(&id, key, source, true).is_err());
    }
    let tail = store.page(&id, None, 1)?;
    assert_eq!(tail.images.len(), 1);
    writeln!(
        long,
        "{}",
        json!({"step_index":2,"type":"TOOL_RESPONSE","content":"regenerated"})
    )?;
    assert!(store.page(&id, tail.before.as_deref(), 1).is_err());
    assert!(store.history_image(&id, key, source, true).is_err());
    writeln!(log, "{}", json!({"step_index":1,"type":"SYSTEM_MESSAGE"}))?;
    assert_eq!(store.page(&id, None, 100)?.images.len(), 1);
    assert!(local_path("file:///ignored/../other").is_none());
    assert!(local_path("file:///ignored/%2e%2e/other").is_none());
    Ok(())
}

#[test]
fn archived_annotation_beats_index_and_cannot_grant_files() -> Result<()> {
    let tmp = tempfile::tempdir()?;
    let base = seed(tmp.path(), "antigravity", tmp.path())?;
    let store = Store::new(tmp.path());
    let db = Connection::open(base.join(DATABASE))?;
    db.execute_batch("PRAGMA journal_mode=WAL;")?;
    db.execute("INSERT INTO conversations_fts VALUES (?1,1)", [CID])?;
    let item = store.list()?.pop().unwrap();
    let id = item["id"].as_str().unwrap();
    assert_eq!(item["archived"], true);
    assert!(store.project(id).is_err());
    fs::create_dir(base.join("annotations"))?;
    let annotation = base.join(format!("annotations/{CID}.pbtxt"));
    fs::write(
        &annotation,
        "title: \"新标题\"\nchild { archived: true title: \"nested\" }\n# archived: true\n",
    )?;
    let item = store.list()?.pop().unwrap();
    assert_eq!(item["title"], "新标题");
    assert_eq!(item["archived"], false);
    fs::write(annotation, "archived: true")?;
    assert!(store.project(id).is_err());
    Ok(())
}

#[test]
fn rewind_before_projection_preserves_turn_and_rejects_old_cursor() -> Result<()> {
    let tmp = tempfile::tempdir()?;
    let base = seed(tmp.path(), "antigravity", tmp.path())?;
    let store = Store::new(tmp.path());
    let id = store.list()?[0]["id"].as_str().unwrap().to_string();
    let first = store.page(&id, None, 1)?;
    let previous = store.page(&id, first.before.as_deref(), 1)?;
    assert_eq!(previous.messages[0]["turnId"], first.messages[0]["turnId"]);
    let mut log = fs::OpenOptions::new()
        .append(true)
        .open(base.join(transcript::path(CID)))?;
    for step in [
        json!({"step_index":2,"type":"PLANNER_RESPONSE","content":"private-suffix"}),
        json!({"step_index":1,"type":"SYSTEM_MESSAGE","content":"private-system"}),
        json!({"step_index":2,"type":"PLANNER_RESPONSE","content":"replacement"}),
    ] {
        writeln!(log, "{step}")?;
    }
    assert!(store.page(&id, first.before.as_deref(), 1).is_err());
    let current = store.page(&id, None, 100)?;
    assert_eq!(current.messages.len(), 2);
    assert_eq!(current.messages[1]["text"], "replacement");
    assert!(!json!(current.messages).to_string().contains("private-"));
    Ok(())
}

#[cfg(unix)]
#[test]
fn link_at_surface_log_or_sqlite_sidecar_is_refused() -> Result<()> {
    use std::os::unix::fs::symlink;
    let tmp = tempfile::tempdir()?;
    let base = seed(tmp.path(), "antigravity", tmp.path())?;
    let store = Store::new(tmp.path());
    let id = store.list()?[0]["id"].as_str().unwrap().to_string();
    let brain = base.join("brain");
    fs::rename(&brain, base.join("outside"))?;
    symlink(base.join("outside"), &brain)?;
    assert!(store.page(&id, None, 1).is_err());
    symlink(base.join("other"), base.join(format!("{DATABASE}-wal")))?;
    assert!(store.identity().is_err());
    assert!(store.list().is_err());
    fs::remove_file(base.join(format!("{DATABASE}-wal")))?;
    symlink(&base, base.with_file_name("antigravity-cli"))?;
    assert!(store.identity().is_err());
    Ok(())
}
