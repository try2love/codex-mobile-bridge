//! A real, password-protected gateway scoped to one synthetic transcript.
use super::{api_fixture_with_native_home, router};
use anyhow::{Context, Result, ensure};
use axum::{
    extract::Request,
    http::{Method, StatusCode},
    middleware::{self, Next},
    response::{IntoResponse, Response},
};
use base64::{Engine, engine::general_purpose::STANDARD};
use rusqlite::{Connection, params};
use serde_json::{Value, json};
use std::{
    fs::{self, File},
    io::{BufWriter, Write},
    net::{Ipv4Addr, SocketAddr},
    path::{Path, PathBuf},
    sync::Arc,
};
use tokio::net::TcpListener;
use uuid::Uuid;

const MAIN: &str = "12345678-1234-4234-9234-123456789012";
const OTHER: &str = "22345678-1234-4234-9234-123456789012";
const PREVIEW_PNG: &str = "iVBORw0KGgoAAAANSUhEUgAAAHgAAABICAIAAACyfKYoAAAAuklEQVR4nO3QQQ3CUBQAwfqpCwyhCwEY4tKkd+6YaNif10lWwGa2z/nVH9ryg5sEGvSsQIOeFWjQswK9APT+fK/Z8XqsGWjQoEGDBg0aNGjQoEHnoKBBgwYNGnRdDgoaNGjQoEHX5aCgQYMGDRp0XQ4KGjRo0KBB1+WgoEGDBg0adF0OCho0aNCgQdfloKBBgwYNGnRdDgoaNGjQoEHX5aCgQYMGDfo20Low0KBnBRr0rECDnhVo0LP6AfyDXiydCbqfAAAAAElFTkSuQmCC";

async fn fixture_routes(request: Request, next: Next) -> Response {
    let path = request.uri().path();
    if !path.starts_with("/api/") {
        return next.run(request).await;
    }
    let upload_action = path
        .strip_prefix("/api/desktop-sessions/antigravity/uploads/")
        .or_else(|| path.strip_prefix("/api/desktop-sessions/deepseek/uploads/"))
        .and_then(|tail| tail.split_once('/'))
        .filter(|(id, _)| Uuid::parse_str(id).is_ok())
        .map(|(_, action)| action);
    let allowed = match *request.method() {
        Method::GET => {
            matches!(
                path,
                "/api/auth"
                    | "/api/clients"
                    | "/api/updates"
                    | "/api/sessions"
                    | "/api/session-transfers"
                    | "/api/display-preferences"
                    | "/api/mobile/events"
                    | "/api/desktop-sessions/deepseek/list"
                    | "/api/desktop-sessions/deepseek/organization"
                    | "/api/desktop-sessions/deepseek/projects"
                    | "/api/desktop-sessions/deepseek/create-models"
                    | "/api/desktop-sessions/deepseek/accounts"
                    | "/api/desktop-sessions/deepseek/account"
                    | "/api/desktop-sessions/deepseek/catalog"
                    | "/api/desktop-sessions/deepseek/tasks"
                    | "/api/desktop-sessions/deepseek/access"
                    | "/api/desktop-sessions/deepseek/notifications"
                    | "/api/desktop-sessions/deepseek/detail"
                    | "/api/desktop-sessions/deepseek/sync"
                    | "/api/desktop-sessions/deepseek/workspace"
                    | "/api/desktop-sessions/deepseek/workspace/info"
                    | "/api/desktop-sessions/deepseek/workspace/preview"
                    | "/api/desktop-sessions/deepseek/workspace/download"
                    | "/api/desktop-sessions/zcode/list"
                    | "/api/desktop-sessions/antigravity/list"
                    | "/api/desktop-sessions/antigravity/accounts"
                    | "/api/desktop-sessions/antigravity/account"
                    | "/api/desktop-sessions/antigravity/detail"
                    | "/api/desktop-sessions/antigravity/catalog"
                    | "/api/desktop-sessions/antigravity/side-chat"
                    | "/api/desktop-sessions/antigravity/access"
                    | "/api/desktop-sessions/antigravity/sync"
                    | "/api/desktop-sessions/antigravity/tasks"
                    | "/api/desktop-sessions/antigravity/workspace"
                    | "/api/desktop-sessions/antigravity/workspace/info"
                    | "/api/desktop-sessions/antigravity/workspace/preview"
                    | "/api/desktop-sessions/antigravity/workspace/download"
                    | "/api/desktop-sessions/zcode/detail"
                    | "/api/desktop-sessions/zcode/sync"
                    | "/api/desktop-sessions/zcode/workspace"
                    | "/api/desktop-sessions/zcode/workspace/info"
                    | "/api/desktop-sessions/zcode/workspace/preview"
                    | "/api/desktop-sessions/zcode/workspace/download"
                    | "/api/desktop-sessions/claude/list"
                    | "/api/desktop-sessions/claude/detail"
                    | "/api/desktop-sessions/claude/sync"
                    | "/api/desktop-sessions/claude/notifications"
                    | "/api/desktop-sessions/claude/workspace"
                    | "/api/desktop-sessions/claude/workspace/info"
                    | "/api/desktop-sessions/claude/workspace/preview"
                    | "/api/desktop-sessions/claude/workspace/download"
            ) || upload_action == Some("preview")
                || ["deepseek", "antigravity"].iter().any(|provider| {
                    path.strip_prefix(&format!("/api/desktop-sessions/{provider}/images/"))
                        .is_some_and(|id| {
                            id.len() == 64 && id.bytes().all(|b| b.is_ascii_hexdigit())
                        })
                })
                || path
                    .strip_prefix("/api/sessions/")
                    .and_then(|tail| tail.split_once('/'))
                    .is_some_and(|(id, action)| {
                        matches!(id, MAIN | OTHER)
                            && (matches!(
                                action,
                                "sync"
                                    | "timeline"
                                    | "changes"
                                    | "detail"
                                    | "notifications"
                                    | "workspace"
                                    | "workspace/info"
                                    | "workspace/preview"
                                    | "workspace/download"
                            ) || action.strip_prefix("desktop-images/").is_some_and(|id| {
                                id.len() == 64 && id.bytes().all(|b| b.is_ascii_hexdigit())
                            }))
                    })
        }
        Method::POST => {
            matches!(
                path,
                "/api/login"
                    | "/api/logout"
                    | "/api/activity"
                    | "/api/updates"
                    | "/api/display-preferences"
                    | "/api/mobile/events/read"
                    | "/api/desktop-sessions/deepseek/resume"
                    | "/api/desktop-sessions/deepseek/create"
                    | "/api/desktop-sessions/deepseek/fork"
                    | "/api/desktop-sessions/deepseek/pin"
                    | "/api/desktop-sessions/deepseek/organization"
                    | "/api/desktop-sessions/deepseek/archive"
                    | "/api/desktop-sessions/deepseek/rename"
                    | "/api/desktop-sessions/deepseek/compact"
                    | "/api/desktop-sessions/deepseek/stop-task"
                    | "/api/desktop-sessions/deepseek/settings"
                    | "/api/desktop-sessions/deepseek/access"
                    | "/api/desktop-sessions/deepseek/prediction"
                    | "/api/desktop-sessions/deepseek/goal"
                    | "/api/desktop-sessions/deepseek/notifications"
                    | "/api/desktop-sessions/deepseek/uploads"
                    | "/api/desktop-sessions/deepseek/send"
                    | "/api/desktop-sessions/deepseek/respond"
                    | "/api/desktop-sessions/deepseek/stop"
                    | "/api/desktop-sessions/antigravity/resume"
                    | "/api/desktop-sessions/antigravity/create-side-chat"
                    | "/api/desktop-sessions/antigravity/uploads"
                    | "/api/desktop-sessions/antigravity/settings"
                    | "/api/desktop-sessions/antigravity/send"
                    | "/api/desktop-sessions/antigravity/queue-action"
                    | "/api/desktop-sessions/antigravity/access"
                    | "/api/desktop-sessions/antigravity/compact"
                    | "/api/desktop-sessions/antigravity/respond"
                    | "/api/desktop-sessions/antigravity/stop"
            ) || upload_action == Some("thumb")
        }
        _ => false,
    };
    if !allowed {
        return StatusCode::NOT_FOUND.into_response();
    }
    next.run(request).await
}

const EDIT_FILE: &str = "src/名字.rs";

fn edit_fixture() -> bool {
    std::env::var_os("CMB_TEST_RECORDED_EDITS").is_some()
}

fn claude_edit() -> (&'static str, Value) {
    if std::env::var("CMB_TEST_RECORDED_EDITS").as_deref() != Ok("context") {
        return (
            EDIT_FILE,
            json!({"filePath":EDIT_FILE,"structuredPatch":[{
                "oldStart":12,"oldLines":2,"newStart":12,"newLines":2,"lines":[" context","-before","+after"]
            }]}),
        );
    }
    let target = "src/labels.js";
    let original = (1..=100)
        .map(|i| format!("const text{i} = \"line {i}\";\n"))
        .collect::<String>();
    let hunks = [26,60].map(|which| {
        let mut lines = Vec::new();
        for i in which-3..=which+3 {
            if i == which {
                lines.push(format!("-const text{i} = \"line {i}\";"));
                lines.push(format!("+const text{i} = \"changed {i}\";"));
                if which==60 { lines.push("+const extra = true;".into()); }
            } else {lines.push(format!(" const text{i} = \"line {i}\";"));}
        }
        json!({"oldStart":which-3,"oldLines":7,"newStart":which-3,"newLines":if which==60 {8} else {7},"lines":lines})
    });
    (
        target,
        json!({"filePath":target,"originalFile":original,"structuredPatch":hunks}),
    )
}

fn message(role: &str, text: &str) -> Value {
    let kind = if role == "user" {
        "input_text"
    } else {
        "output_text"
    };
    json!({"type":"response_item","payload":{"type":"message","role":role,"content":[{"type":kind,"text":text}]}})
}

fn output(item: usize) -> String {
    if item == 23 {
        format!(
            "Long detail marker\n{}SECOND CHUNK\n{}",
            "a".repeat(16000),
            "b".repeat(2000)
        )
    } else {
        "Earlier tool output".into()
    }
}

fn reply(index: usize, folder: &str) -> String {
    match index {
        87 => format!(
            "Answer 87\n\n{}\n\n[late.md]({folder}/late.md)",
            "x".repeat(17000)
        ),
        88 => format!("Answer 88\n\n[report.md]({folder}/report.md)"),
        _ => format!("Answer {index}"),
    }
}

pub(super) async fn seed_deepseek(
    root: &Path,
    project: &Path,
    control: bool,
) -> Result<tokio::process::Child> {
    use tokio::process::Command;
    let bundle = bridge_dsh_package::export(root)?;
    ensure!(
        Command::new("tar")
            .current_dir(root)
            .arg("-xf")
            .arg(bundle["tarPath"].as_str().unwrap())
            .status()
            .await?
            .success()
    );
    let folder = project.to_string_lossy().replace('\\', "/");
    let mut records = Vec::new();
    let mut push = |kind: &str, data: Value| {
        let seq = records.len();
        records.push(
            json!({"event":{"seq":seq,"type":kind,"time":1700000000000u64+seq as u64,"data":data}}),
        );
    };
    for turn in 0..90 {
        push("turn/start", json!({"turn":turn}));
        push(
            "user/message",
            json!({"turn":turn,"content":format!("Question {turn}")}),
        );
        if turn == 0 {
            push(
                "user/message",
                json!({"content":[{"type":"image","attachment":{"attachmentId":"private-image","name":"test.png","mediaType":"image/png","bytes":68}}]}),
            );
        }
        if turn == 89 && edit_fixture() {
            push(
                "tool/call",
                json!({"name":"edit","turn":turn,"callId":"edit-1","step":0,
                "arguments":json!({"file_path":EDIT_FILE,"old_string":"proposal","new_string":"unapplied"}).to_string()}),
            );
            push(
                "tool/result",
                json!({"turn":turn,"step":0,"message":{"source":{"kind":"tool","callId":"edit-1"},"isError":false},
                "meta":{"diffs":[{"path":EDIT_FILE,"oldText":"before","newText":"after"}]}}),
            );
        } else if turn == 89 {
            for item in 0..24 {
                push(
                    "tool/result",
                    json!({"name":format!("fixture-command-{item}"),"output":output(item),"metadata":"private-tool"}),
                );
            }
        }
        let model = format!("历史模型 {turn}");
        let effort = match turn {
            89 => Some("high"),
            88 => Some("off"),
            _ => None,
        };
        push(
            "request/header",
            json!({"header":{"config":{"provider":"","model":model,"reasoningEffort":effort,"token":"private-config"}}}),
        );
        push(
            "assistant/message",
            json!({"turn":turn,"message":{"source":{"provider":"","model":model},"content":reply(turn,&folder)}}),
        );
        push(
            "turn/end",
            json!({"turn":turn,"reason":{"kind":"completed"}}),
        );
    }
    let row = json!({"sessionId":"session-one","cwd":project,"running":false,"updatedAt":1700000000000u64,
        "projections":{"values":{"title":"Transfer HTTP fixture","goal":{"objective":"private-goal"}}}});
    let child = json!({"sessionId":"child","origin":"subagent","cwd":project});
    let archived = json!({"sessionId":"archived","cwd":project});
    fs::write(
        root.join("dsh-history.json"),
        serde_json::to_vec(
            &json!({"items":[row,child,archived],"records":records,"control":control}),
        )?,
    )?;
    start_deepseek(root).await
}

pub(super) async fn start_deepseek(root: &Path) -> Result<tokio::process::Child> {
    use std::{process::Stdio, time::Duration};
    use tokio::process::Command;
    let ready = root.join("ready");
    if ready.try_exists()? {
        fs::remove_file(&ready)?;
    }
    let script =
        Path::new(env!("CARGO_MANIFEST_DIR")).join("../../tests/fixtures/dsh-manual-host.mjs");
    let mut host = Command::new("node")
        .arg(script)
        .arg("history")
        .current_dir(root)
        .stdin(Stdio::piped())
        .kill_on_drop(true)
        .spawn()
        .context("start the Harness test host with node on PATH")?;
    tokio::time::timeout(Duration::from_secs(10), async {
        while !ready.try_exists()? {
            ensure!(
                host.try_wait()?.is_none(),
                "Harness plugin stopped during startup"
            );
            tokio::time::sleep(Duration::from_millis(25)).await;
        }
        Ok::<_, anyhow::Error>(())
    })
    .await??;
    Ok(host)
}

pub(super) async fn stop_deepseek(mut host: tokio::process::Child) -> Result<()> {
    drop(host.stdin.take());
    ensure!(
        tokio::time::timeout(std::time::Duration::from_secs(5), host.wait())
            .await??
            .success()
    );
    Ok(())
}

pub(super) fn seed_antigravity(home: &Path, project: &Path) -> Result<()> {
    let root = home.join(".gemini/antigravity");
    let logs = root.join(format!("brain/{MAIN}/.system_generated/logs"));
    fs::create_dir_all(&logs)?;
    let db = Connection::open(root.join("conversation_summaries.db"))?;
    db.execute_batch("CREATE TABLE conversation_summaries(conversation_id TEXT PRIMARY KEY,title,preview,last_modified_time,workspace_uris,source,step_count,nesting_depth,parent_conversation_id);")?;
    let uri = url::Url::from_directory_path(project).unwrap().to_string();
    db.execute("INSERT INTO conversation_summaries VALUES (?1,'Transfer HTTP fixture','','2026-12-24T08:00:00Z',?2,'CORTEX_TRAJECTORY_SOURCE_CLI',228,0,NULL)",params![MAIN,json!([uri]).to_string()])?;
    db.execute("INSERT INTO conversation_summaries VALUES (?1,'Review worker','','2026-12-24T08:00:00Z','','',2,1,?2)",params![OTHER,MAIN])?;
    let child = root.join(format!("brain/{OTHER}/.system_generated/logs"));
    fs::create_dir_all(&child)?;
    fs::write(
        child.join("transcript.jsonl"),
        format!(
            "{}\n{}\n",
            json!({"type":"USER_INPUT","content":"Review request"}),
            json!({"type":"PLANNER_RESPONSE","content":"Review complete","thinking":"private-thinking"})
        ),
    )?;
    let system = logs.parent().unwrap();
    let swarm = system.join("swarm");
    fs::create_dir(&swarm)?;
    fs::write(
        swarm.join("plan.json"),
        json!({"goal":{"title":"Review board","line":"Verify the project"}}).to_string(),
    )?;
    fs::write(swarm.join("members.json"),json!({"members":{"reviewer":{"conversation_id":OTHER,"role":"Reviewer","phase":"RUNNING"}}}).to_string())?;
    fs::write(
        swarm.join("board.jsonl"),
        json!({"agent":"reviewer","text":"Checked the report","private":"private-board"})
            .to_string(),
    )?;
    fs::create_dir(system.join("tasks"))?;
    fs::write(system.join("tasks/task-12.log"), "Build output")?;
    let mut output_file = BufWriter::new(File::create(logs.join("transcript.jsonl"))?);
    let image = project.join("fixture.png");
    fs::write(&image,STANDARD.decode("iVBORw0KGgoAAAANSUhEUgAAAAEAAAABCAQAAAC1HAwCAAAAC0lEQVR42mNkYAAAAAYAAjCB0C8AAAAASUVORK5CYII=")?)?;
    let image_uri = url::Url::from_file_path(image).unwrap().to_string();
    let mut i = 0;
    let mut push = |mut row: Value| -> Result<()> {
        row["step_index"] = json!(i);
        i += 1;
        writeln!(output_file, "{row}")?;
        Ok(())
    };
    let folder = project.to_string_lossy().replace('\\', "/");
    for index in 0..90 {
        let mut question = json!({"type":"USER_INPUT","content":format!("<USER_REQUEST>Question {index}</USER_REQUEST><ADDITIONAL_METADATA>private-meta</ADDITIONAL_METADATA>")});
        if index == 89 {
            question["media"] =
                json!([{"uri":image_uri,"mime_type":"image/png","metadata":"private-media"}]);
        }
        push(question)?;
        if index == 89 && edit_fixture() {
            push(
                json!({"type":"PLANNER_RESPONSE","tool_calls":[{"id":"edit-1","name":"edit_file","status":"DONE",
                "args":{"Path":EDIT_FILE,"Target":"before","Replacement":"after"}}]}),
            )?;
        } else if index == 89 {
            for item in 0..24 {
                push(
                    json!({"type":"PLANNER_RESPONSE","tool_calls":[{"name":format!("fixture-command-{item}"),"metadata":"private-tool"}]}),
                )?;
                push(json!({"type":"TOOL_RESPONSE","content":output(item)}))?;
            }
        }
        push(
            json!({"type":"PLANNER_RESPONSE","content":reply(index,&folder),"thinking":"private-thinking",
            "model":format!("历史模型 {index}"),"effort":match index {89=>Some("high"),88=>Some("off"),_=>None}}),
        )?;
    }
    output_file.flush()?;
    Ok(())
}

pub(super) fn seed_zcode(home: &Path, project: &Path) -> Result<()> {
    let root = home.join(".zcode");
    fs::create_dir_all(root.join("v2"))?;
    fs::create_dir_all(root.join("cli/db"))?;
    let index = Connection::open(root.join("v2/tasks-index.sqlite"))?;
    index.execute_batch("CREATE TABLE tasks(task_id,title,workspace_path,updated_at,archived,deleted,host_id,provider,workspace_identity,model);")?;
    let cwd = project.to_str().unwrap();
    index.execute("INSERT INTO tasks VALUES(?1,'Transfer HTTP fixture',?2,1700000000000,0,0,'local','glm',NULL,'Flash')",params![MAIN,cwd])?;
    let mut db = Connection::open(root.join("cli/db/db.sqlite"))?;
    let tx = db.transaction()?;
    tx.execute_batch("CREATE TABLE session(id PRIMARY KEY,directory,time_deleted);
        CREATE TABLE message(id PRIMARY KEY,session_id,sequence INTEGER,time_created INTEGER,data);
        CREATE TABLE part(id PRIMARY KEY,session_id,message_id,sequence INTEGER,time_created INTEGER,data);
        CREATE TABLE model_usage(session_id,turn_id,assistant_message_id,model_id,variant,status,completed_at,attempt_index);
        CREATE INDEX parts ON part(session_id,message_id);")?;
    tx.execute("INSERT INTO session VALUES(?1,?2,NULL)", params![MAIN, cwd])?;
    let mut sequence = 0;
    let mut push = |key: String, mut data: Value, part: Value| -> Result<()> {
        data["semantics"] = json!({"uiVisibility":"visible"});
        sequence += 1;
        tx.execute(
            "INSERT INTO message VALUES(?1,?2,?3,?4,?5)",
            params![
                key,
                MAIN,
                sequence,
                1700000000000_i64 + sequence,
                data.to_string()
            ],
        )?;
        tx.execute(
            "INSERT INTO part VALUES(?1,?2,?1,0,0,?3)",
            params![key, MAIN, part.to_string()],
        )?;
        Ok(())
    };
    for index in 0..90 {
        let turn = format!("turn-{index}");
        push(
            format!("in-{index}"),
            json!({"role":"user","anchor":{"turnId":turn}}),
            json!({"type":"text","text":format!("Question {index}")}),
        )?;
        if index == 89 && edit_fixture() {
            let prefix = (1..=12).map(|n| format!("line {n}\n")).collect::<String>();
            push(
                "applied-edit".into(),
                json!({"role":"assistant","anchor":{"turnId":turn},"finish":"tool-calls"}),
                json!({"type":"tool","tool":"edit","state":{"status":"completed","input":{"filePath":EDIT_FILE},
                    "metadata":{"filediff":{"file":EDIT_FILE,"before":format!("{prefix}before\n"),"after":format!("{prefix}after\n")}}}}),
            )?;
        } else if index == 89 {
            for item in 0..24 {
                push(
                    format!("command-{item}"),
                    json!({"role":"assistant","anchor":{"turnId":turn},"finish":"tool-calls"}),
                    json!({"type":"tool","tool":format!("fixture-command-{item}"),"state":{"status":"completed","output":output(item)}}),
                )?;
            }
        }
        let key = format!("out-{index}");
        push(
            key.clone(),
            json!({"role":"assistant","anchor":{"turnId":turn},"finish":"stop","parentID":format!("in-{index}")}),
            json!({"type":"text","text":reply(index,&cwd.replace('\\',"/"))}),
        )?;
        if index >= 87 {
            tx.execute(
                "INSERT INTO model_usage VALUES(?1,?2,?3,?4,?5,'completed',42,1)",
                params![
                    MAIN,
                    turn,
                    key,
                    format!("历史模型 {index}"),
                    match index {
                        89 => Some("high"),
                        88 => Some("off"),
                        _ => None,
                    }
                ],
            )?;
        }
    }
    tx.commit()?;
    Ok(())
}

pub(super) fn seed_claude(profile: &Path, project: &Path) -> Result<PathBuf> {
    let cwd = project.to_str().unwrap();
    let folder = cwd.replace('\\', "/");
    let slug = cwd.replace(|c: char| !c.is_ascii_alphanumeric(), "-");
    let dir = profile.join("projects").join(slug);
    fs::create_dir_all(&dir)?;
    let path = dir.join(format!("{MAIN}.jsonl"));
    let mut file = BufWriter::new(File::create(&path)?);
    writeln!(
        file,
        "{}",
        json!({"type":"custom-title","sessionId":MAIN,"customTitle":"Transfer HTTP fixture"})
    )?;
    if edit_fixture() {
        let (target, receipt) = claude_edit();
        for record in [
            json!({"type":"user","uuid":"question","sessionId":MAIN,"cwd":cwd,"message":{"content":"Inspect recorded files"}}),
            json!({"type":"assistant","uuid":"invocation","sessionId":MAIN,"cwd":cwd,"message":{"content":[{"type":"tool_use","name":"Edit","id":"edit-1","input":{"file_path":target}}]}}),
            json!({"type":"user","uuid":"receipt","sessionId":MAIN,"cwd":cwd,"toolUseResult":receipt,"message":{"content":[{"type":"tool_result","tool_use_id":"edit-1","is_error":false,"content":"ok"}]}}),
            json!({"type":"assistant","uuid":"done","sessionId":MAIN,"cwd":cwd,"message":{"stop_reason":"end_turn","content":"Review fixture ready"}}),
        ] {
            writeln!(file, "{record}")?;
        }
        file.flush()?;
        return Ok(path);
    }
    let mut push = |role: &str, id: String, message: Value| {
        writeln!(
            file,
            "{}",
            json!({"type":role, "uuid":id, "sessionId":MAIN, "cwd":cwd,"message":message})
        )
    };
    for index in 0..90 {
        push(
            "user",
            format!("user-{index}"),
            json!({"content": format!("Question {index}")}),
        )?;
        if index == 89 {
            for item in 0..24 {
                let call = format!("command-{item}");
                push(
                    "assistant",
                    format!("tool-{item}"),
                    json!({"content":[{"type":"tool_use","id":call,"name":"Bash","input":{"command":format!("fixture-command-{item}"),"extra":"private-args"}}]}),
                )?;
                push(
                    "user",
                    format!("result-{item}"),
                    json!({"content":[{"type":"tool_result","tool_use_id":call,"content":output(item)}]}),
                )?;
            }
        }
        let mut answer = json!({"content":reply(index, &folder),"stop_reason":"end_turn"});
        if index >= 87 {
            answer["model"] = json!(format!("历史模型 {index}"));
        }
        if index >= 88 {
            answer["effort"] = json!(if index == 89 { "high" } else { "off" });
        }
        push("assistant", format!("answer-{index}"), answer)?;
    }
    file.flush()?;
    Ok(path)
}

fn write_thread(
    home: &Path,
    database: &Connection,
    id: &str,
    title: &str,
    images: bool,
) -> Result<PathBuf> {
    let path = home.join("sessions").join(format!("{id}.jsonl"));
    let mut file = BufWriter::new(File::create(&path)?);
    let mut append = |record: Value| writeln!(file, "{record}");
    append(json!({"type":"session_meta","payload":{"id":id}}))?;
    let folder = home.to_string_lossy().replace('\\', "/");
    let count = if id == MAIN { 90 } else { 1 };
    for index in 0..count {
        let turn = format!("turn-{index}");
        append(json!({"type":"event_msg","payload":{"type":"task_started","turn_id":turn}}))?;
        if index >= 87 {
            let mut label = json!({"turn_id":turn,"model":format!("历史模型 {index}")});
            if index >= 88 {
                label["effort"] = json!(if index == 88 { "off" } else { "high" });
            }
            append(json!({"type":"turn_context","payload":label}))?;
        }
        let question = if id == MAIN {
            format!("Question {index}")
        } else {
            "Other session question".into()
        };
        let mut prompt = message("user", &question);
        if images && index == 89 {
            let upload = home.join("user-upload.png");
            fs::write(&upload, STANDARD.decode(PREVIEW_PNG)?)?;
            prompt["payload"]["content"]
                .as_array_mut()
                .unwrap()
                .push(json!({"type":"localImage", "path":upload}));
        }
        append(prompt)?;
        if index == 89 {
            for item in 0..if images { 1 } else { 24 } {
                let call = format!("command-{item}");
                let args = json!({"command":format!("fixture-command-{item}")});
                let output = output(item);
                append(
                    json!({"type":"response_item","payload":{"type":"function_call","name":"shell_command","call_id":call,"arguments":args.to_string()}}),
                )?;
                append(
                    json!({"type":"response_item","payload":{"type":"function_call_output","call_id":call,"output":output}}),
                )?;
            }
        }
        if images && index == 89 {
            let native = home.join("native-preview.png");
            fs::write(&native, STANDARD.decode(PREVIEW_PNG)?)?;
            let uri = url::Url::from_file_path(native).unwrap().to_string();
            append(
                json!({"type":"event_msg","payload":{"type":"item_completed","thread_id":id,
                "turn_id":turn,"item":{"type":"ImageView","id":"native-preview","path":uri}}}),
            )?;
            append(
                json!({"type":"response_item","payload":{"type":"function_call","name":"fixture_screenshot",
                "call_id":"tool-preview","arguments":"{}"}}),
            )?;
            append(
                json!({"type":"response_item","payload":{"type":"function_call_output","call_id":"tool-preview",
                "output":{"content":[{"type":"image","mimeType":"image/png","data":PREVIEW_PNG}]}}}),
            )?;
        }
        let answer = if id == OTHER {
            "Other session answer".into()
        } else {
            reply(index, &folder)
        };
        append(message("assistant", &answer))?;
        append(json!({"type":"event_msg","payload":{"type":"task_complete","turn_id":turn}}))?;
    }
    file.flush()?;
    database.execute(
        "INSERT INTO threads VALUES (?1,?2,?3,1790000000,0,'codex_cli_rs','cli',?4,'openai')",
        params![id, title, home.to_string_lossy(), path.to_string_lossy()],
    )?;
    Ok(path)
}

fn seed(home: &Path, mode: &str) -> Result<Value> {
    fs::create_dir(home.join("sessions"))?;
    fs::write(home.join("report.md"), "Fixture file preview")?;
    fs::write(home.join("late.md"), "Long body file preview")?;
    let database = Connection::open(home.join("state_5.sqlite"))?;
    database.execute_batch("CREATE TABLE threads(id TEXT PRIMARY KEY, title TEXT, cwd TEXT, updated_at INT, archived INT, originator TEXT, source TEXT, rollout_path TEXT, model_provider TEXT);")?;
    let rollout = write_thread(
        home,
        &database,
        MAIN,
        "Transfer HTTP fixture",
        mode == "transfer-images",
    )?;
    if mode == "transfer-review" {
        let changes = if edit_fixture() {
            json!([
                {"path":"src/title.rs","kind":{"type":"update"},"diff":"@@ -1 +1 @@\n-old_title\n+new_title\n"},
                {"path":"src/状态.rs","kind":{"type":"update"},"diff":"@@ -2 +2 @@\n-ready = false\n+ready = true\n"},
                {"path":"empty.txt","kind":{"type":"update"}}
            ])
        } else {
            let content = (0..60)
                .map(|i| format!("recorded-line-{i} {}", "界😀".repeat(200)))
                .chain(std::iter::once("review-tail-verified".to_owned()))
                .collect::<Vec<_>>()
                .join("\n");
            json!([
                {"path":"src/recorded.rs","kind":{"type":"add"},"diff":content},
                {"path":"deleted.txt","kind":{"type":"delete"},"diff":"saved deleted content\n"},
                {"path":"not-saved.txt","kind":{"type":"update"}}
            ])
        };
        let mut file = fs::OpenOptions::new().append(true).open(&rollout)?;
        for record in [
            json!({"type":"event_msg","payload":{"type":"task_started","turn_id":"review"}}),
            message("user", "Inspect recorded files"),
            json!({"type":"event_msg","payload":{"type":"item_completed","item":{"type":"FileChange","status":"completed","changes":changes}}}),
            message("assistant", "Review fixture ready"),
            json!({"type":"event_msg","payload":{"type":"task_complete","turn_id":"review"}}),
        ] {
            writeln!(file, "{record}")?;
        }
        return Ok(json!({"rollout":rollout}));
    }
    if mode == "transfer" {
        return Ok(Value::Null);
    }
    let other = write_thread(home, &database, OTHER, "Other transfer fixture", false)?;
    if mode == "transfer-images" {
        return Ok(Value::Null);
    }
    let image = home.join("watch.png");
    fs::write(&image,STANDARD.decode("iVBORw0KGgoAAAANSUhEUgAAAAEAAAABCAQAAAC1HAwCAAAAC0lEQVR42mP8/x8AAwMCAO+/pGsAAAAASUVORK5CYII=")?)?;
    Ok(json!({"rollout":rollout,"other":other,"image":image}))
}

// The original watch fixture substitutes a read-only owner for an installed app.
// Only the two synthetic threads have an owner. No production admission depends on JSONL.
fn observe(home: &Path, id: Uuid) -> Option<String> {
    assert!(matches!(id.to_string().as_str(), MAIN | OTHER));
    let source = fs::read_to_string(home.join("sessions").join(format!("{id}.jsonl"))).unwrap();
    for line in source.lines().rev() {
        let Ok(record) = serde_json::from_str::<Value>(line) else {
            continue;
        };
        if record["type"] == "event_msg" {
            match record["payload"]["type"].as_str() {
                Some("task_started") => {
                    return record["payload"]["turn_id"].as_str().map(str::to_owned);
                }
                Some("task_complete" | "turn_aborted") => return None,
                _ => (),
            }
        }
    }
    None
}

#[tokio::test]
#[ignore = "Playwright controls the private listener and signals teardown on stdin"]
async fn serve() -> Result<()> {
    let mode = std::env::var("CMB_BROWSER_FIXTURE")?;
    ensure!(
        matches!(
            mode.as_str(),
            "transfer"
                | "transfer-review"
                | "transfer-watch"
                | "transfer-images"
                | "transfer-claude"
                | "transfer-deepseek"
                | "transfer-deepseek-control"
                | "transfer-zcode"
                | "transfer-antigravity"
                | "transfer-antigravity-control"
        ),
        "Launch from Playwright"
    );
    #[cfg(any(windows, target_os = "linux"))]
    let native = if mode == "transfer-antigravity-control" {
        let Some(native) = super::native_fixture::Fixture::start_in_profile(true)? else {
            return Ok(());
        };
        Some(native)
    } else {
        None
    };
    let root = Path::new(env!("CARGO_MANIFEST_DIR"))
        .ancestors()
        .nth(2)
        .unwrap()
        .join(".tmp");
    fs::create_dir_all(&root)?;
    let temp = tempfile::Builder::new()
        .prefix("transfer-browser-")
        .tempdir_in(root)?;
    #[cfg(any(windows, target_os = "linux"))]
    let native_home = native.as_ref().map(|fixture| fixture.home.as_path());
    #[cfg(not(any(windows, target_os = "linux")))]
    let native_home = None;
    let mut fixture = api_fixture_with_native_home(temp, None, native_home);
    let socket = TcpListener::bind((Ipv4Addr::LOCALHOST, 0)).await?;
    let origin = format!("http://{}", socket.local_addr()?);
    let gateway = Arc::get_mut(&mut fixture.service).context("Gateway already in use")?;
    gateway.origin.clone_from(&origin);
    gateway.profile.username = "fixture".into();
    gateway.profile.set_password("session-transfer-test-only")?;
    if std::env::var("CMB_TEST_SMALL_RECENT").as_deref() == Ok("1") {
        gateway.history_scans.recent_scan_bytes = 12_000;
    }
    let mut harness = None;
    let source = if matches!(
        mode.as_str(),
        "transfer-claude"
            | "transfer-zcode"
            | "transfer-antigravity"
            | "transfer-antigravity-control"
            | "transfer-deepseek"
            | "transfer-deepseek-control"
    ) {
        let project = fixture._temp.path().join("client-project");
        fs::create_dir(&project)?;
        fs::write(project.join("report.md"), "Fixture file preview")?;
        fs::write(project.join("late.md"), "Long body file preview")?;
        if matches!(
            mode.as_str(),
            "transfer-deepseek" | "transfer-deepseek-control"
        ) {
            harness = Some(
                seed_deepseek(
                    fixture._temp.path(),
                    &project,
                    mode == "transfer-deepseek-control",
                )
                .await?,
            );
            gateway.deepseek.set_enabled(gateway, true).await?;
        } else if mode == "transfer-antigravity-control" {
            #[cfg(any(windows, target_os = "linux"))]
            {
                let native = native.as_ref().context("native fixture")?;
                let uri = url::Url::from_directory_path(&project).unwrap();
                Connection::open(
                    native
                        .home
                        .join(".gemini/antigravity/conversation_summaries.db"),
                )?
                .execute(
                    "UPDATE conversation_summaries SET workspace_uris=?1,source='CORTEX_TRAJECTORY_SOURCE_CASCADE_CLIENT'",
                    [json!([uri.as_str()]).to_string()],
                )?;
                gateway.antigravity.set_enabled(gateway, true).await?;
                super::antigravity_control::serve_browser(native, project, PREVIEW_PNG)?;
            }
            #[cfg(not(any(windows, target_os = "linux")))]
            anyhow::bail!("native fixture requires Windows or Linux");
        } else if mode == "transfer-antigravity" {
            seed_antigravity(fixture._temp.path(), &project)?;
            gateway.antigravity.set_enabled(gateway, true).await?;
        } else if mode == "transfer-zcode" {
            seed_zcode(fixture._temp.path(), &project)?;
            gateway.set_zcode_enabled(true).await?;
        } else {
            seed_claude(gateway.claude.profile_dir(), &project)?;
        }
        let db = Connection::open(gateway.profile.codex_home.join("state_5.sqlite"))?;
        db.execute_batch("CREATE TABLE threads(id TEXT PRIMARY KEY, title TEXT, cwd TEXT, updated_at INT, archived INT, originator TEXT, source TEXT, rollout_path TEXT, model_provider TEXT);")?;
        if native_home.is_some() || mode == "transfer-deepseek-control" {
            json!({"png": PREVIEW_PNG})
        } else {
            Value::Null
        }
    } else {
        seed(&gateway.profile.codex_home, &mode)?
    };
    if mode == "transfer-watch" {
        gateway.history_scans.test_observer = Some(observe);
    }
    let routes = router(fixture.service.clone()).layer(middleware::from_fn(fixture_routes));
    #[cfg(any(windows, target_os = "linux"))]
    let routes = if let Some(native) = &native {
        let service = fixture.service.clone();
        let event = super::antigravity_control::event(native, crate::HookKind::PreInvocation)?;
        routes.layer(middleware::from_fn(move |request: Request, next: Next| {
            let service = service.clone();
            let event = event.clone();
            async move {
                let send = request.uri().path() == "/api/desktop-sessions/antigravity/send";
                let response = next.run(request).await;
                if send && response.status().is_success() {
                    super::antigravity::hook(&service, event).await.unwrap();
                }
                response
            }
        }))
    } else {
        routes
    };
    let server = axum::serve(
        socket,
        routes.into_make_service_with_connect_info::<SocketAddr>(),
    );
    println!(
        "CMB_TRANSFER_READY {}",
        json!({"origin":origin,"source":source})
    );
    std::io::stdout().flush()?;
    let closed = tokio::task::spawn_blocking(|| std::io::stdin().read_line(&mut String::new()));
    tokio::select! {
        result = closed => { result??; },
        result = std::future::IntoFuture::into_future(server) => { result?; anyhow::bail!("Gateway stopped unexpectedly"); },
    }
    fixture.service.shutdown.cancel();
    if let Some(host) = harness {
        stop_deepseek(host).await?;
    }
    ensure!(
        fixture.fake.state.lock().unwrap().launches == 0,
        "Unexpected app-server launch"
    );
    Ok(())
}
