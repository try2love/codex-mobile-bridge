use super::*;
use crate::Codex;
use bridge_app::Library;
use bridge_domain::Search;
use rusqlite::Connection;
use serde_json::json;
use std::{fs, io::Write};

fn insert(db: &Connection, id: Uuid, parent: Uuid, file: &std::path::Path) -> Result<()> {
    let source = json!({"subagent":{"thread_spawn":{"parent_thread_id":parent,
        "agent_nickname":"Scout", "agent_role":"reviewer", "agent_path":"/root/scout"}}});
    db.execute(
        "INSERT INTO threads VALUES(?1,'Worker','/project',2,1,NULL,?2,?3,'Review')",
        params![id.to_string(), source.to_string(), file.to_str()],
    )?;
    Ok(())
}

#[tokio::test]
async fn saved_subagents_require_a_visible_root_and_exact_ancestry() -> Result<()> {
    let home = tempfile::tempdir()?;
    let dir = home.path().join("archived_sessions");
    fs::create_dir(&dir)?;
    let db = Connection::open(home.path().join("state_5.sqlite"))?;
    db.execute_batch("CREATE TABLE threads(id TEXT PRIMARY KEY,title TEXT,cwd TEXT,updated_at INT,archived INT,originator TEXT,source TEXT,rollout_path TEXT,agent_role TEXT)")?;
    let root = Uuid::from_u128(1);
    let first = Uuid::from_u128(2);
    let second = Uuid::from_u128(3);
    let other = Uuid::from_u128(4);
    for id in [root, other] {
        db.execute("INSERT INTO threads VALUES(?1,'Main','/project',1,0,'Codex Desktop','vscode','unused',NULL)", [id.to_string()])?;
    }
    let file = dir.join("nested.jsonl");
    insert(&db, first, root, &file)?;
    insert(&db, second, first, &file)?;
    let unrelated = Uuid::from_u128(5);
    insert(&db, unrelated, other, &file)?;
    db.execute(
        "INSERT INTO threads VALUES(?1,'guardian','/project',2,0,NULL,?2,'unused',NULL)",
        params![
            Uuid::new_v4().to_string(),
            json!({"subagent":{"other":root}}).to_string()
        ],
    )?;
    let codex = Codex::new(home.path().to_owned());
    let tree = serde_json::to_value(codex.subagents(root, None).await?)?;
    let rows = tree["agents"].as_array().unwrap();
    assert_eq!(rows.len(), 2);
    assert_eq!(rows[0]["nickname"], "Scout");
    assert_eq!(rows[0]["role"], "Review");
    assert_eq!(rows[1]["parentId"], first.to_string());
    assert_eq!(rows[1]["archived"], true);
    assert!(codex.subagents(root, Some(unrelated)).await.is_err());
    assert!(codex.subagents(first, Some(second)).await.is_err());
    assert!(codex.subagents(root, Some(root)).await.is_err());
    assert!(codex.history(second, 1).await.is_err());
    assert!(
        codex
            .list(Search {
                archived: true,
                ..Search::default()
            })
            .await?
            .sessions
            .is_empty()
    );

    let mut log = fs::File::create(&file)?;
    writeln!(
        log,
        "{}",
        json!({"type":"session_meta","payload":{"id":second}})
    )?;
    for n in 0..11 {
        writeln!(
            log,
            "{}",
            json!({"type":"event_msg","payload":{"type":"task_started","turn_id":n.to_string()}})
        )?;
        writeln!(
            log,
            "{}",
            json!({"type":"response_item","timestamp":"2026-12-28T11:12:13Z","payload":{"type":"message","role":"user","content":[{"type":"input_text","text":"ask"},{"type":"local_image","path":"/private/image.png"}]}})
        )?;
        writeln!(
            log,
            "{}",
            json!({"type":"response_item","payload":{"type":"message","role":"assistant","content":"done"}})
        )?;
        writeln!(
            log,
            "{}",
            json!({"type":"event_msg","payload":{"type":"task_complete","turn_id":n.to_string()}})
        )?;
    }
    drop(log);
    let detail = serde_json::to_value(codex.subagents(root, Some(second)).await?)?;
    assert_eq!(detail["saved"], true);
    assert_eq!(detail["historyComplete"], false);
    assert_eq!(detail["turns"].as_array().unwrap().len(), 10);
    assert_eq!(detail["turns"][0]["id"], "1");
    assert_eq!(detail["turns"][9]["status"], "completed");
    assert_eq!(
        detail["turns"][9]["messages"][0]["timestamp"],
        "2026-12-28T11:12:13Z"
    );
    assert_eq!(detail["turns"][9]["messages"][1]["text"], "done");
    assert!(!detail.to_string().contains("/private"));
    assert!(codex.subagents(root, Some(first)).await.is_err()); // wrong rollout header
    let escape = home.path().join("outside.jsonl");
    fs::copy(&file, &escape)?;
    db.execute(
        "UPDATE threads SET rollout_path=?1 WHERE id=?2",
        params![escape.to_str(), second.to_string()],
    )?;
    assert!(codex.subagents(root, Some(second)).await.is_err());
    db.execute(
        "UPDATE threads SET rollout_path=?1 WHERE id=?2",
        params![file.to_str(), second.to_string()],
    )?;
    db.execute(
        "UPDATE threads SET source=?1 WHERE id=?2",
        params![
            json!({"subagent":{"thread_spawn":{"parent_thread_id":second}}}).to_string(),
            first.to_string()
        ],
    )?;
    assert!(codex.subagents(root, Some(second)).await.is_err());
    for n in 10..140 {
        insert(&db, Uuid::from_u128(n), root, &file)?;
    }
    let limited = serde_json::to_value(codex.subagents(root, None).await?)?;
    assert_eq!(limited["limited"], true);
    assert_eq!(limited["agents"].as_array().unwrap().len(), 128);
    Ok(())
}
