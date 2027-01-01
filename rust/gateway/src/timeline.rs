use bridge_domain::{
    Activity, History, HistoryPage, HistoryRole, HistoryRow, Message, Session, Text,
};
use serde_json::{Value, json};

pub fn entry(session: &Session) -> Value {
    let project = session
        .cwd
        .trim_end_matches(['/', '\\'])
        .rsplit(['/', '\\'])
        .next()
        .unwrap_or_default();
    let recency = session.updated_at.saturating_mul(1000);
    json!({"host":"local","id":session.id,"title":session.title,"cwd":session.cwd,
        "projectName":project,"projectKey":format!("local|{}",session.cwd),
        "updated_at":session.updated_at,"updatedAt":recency,"recency":recency,"model_provider":session.model_provider,
        "capabilities":{"send":false,"sendModes":{"send":false,"queue":false,"steer":false},
            "projectReferences":false,"attachments":false,"skills":false,"models":false,"stop":false},
        "access":{"gateway":"rust","source":session.source,"runtime":null,"readOnly":true,"canSend":false,
        "canInterrupt":false,"canApprove":false,"canReconnect":false,"canConfigure":false,
        "canUseModes":false,"canUseGoal":false,"canUseSideChat":false,"canEditMessages":false}})
}

pub fn view(history: &History) -> Value {
    let mut metadata = entry(&history.session);
    metadata["connected"] = json!(false);
    metadata["status"] = json!("notLoaded");
    metadata["requests"] = json!([]);
    metadata["queued"] = json!([]);
    metadata["files"] = json!([]);
    metadata["historyComplete"] = json!(!history.has_more);
    let mut turns = Vec::new();
    for turn in &history.turns {
        let messages = turn
            .items
            .iter()
            .map(|item| match item {
                Message::UserMessage {
                    id,
                    content,
                    local_images,
                } => {
                    let text = content
                        .iter()
                        .map(|Text::Text { text }| text.as_str())
                        .collect::<Vec<_>>()
                        .join("\n");
                    let attachments = local_images
                        .iter()
                        .map(|image| json!({"type":"localImage","path":image.path}))
                        .collect::<Vec<_>>();
                    json!({"id":id,"kind":"userMessage","role":"user","text":text,"attachments":attachments})
                }
                Message::AgentMessage { id, text } => {
                    json!({"id":id,"kind":"agentMessage","role":"assistant","text":text})
                }
                Message::ReasoningMessage { id, text } => {
                    json!({"id":id,"kind":"reasoning","role":"activity","text":text})
                }
                Message::ActivityMessage { id, activity } => activity_wire(id, activity),
            })
            .collect::<Vec<_>>();
        turns.push(json!({"id":turn.id,"messages":messages,"status":"notLoaded"}));
    }
    metadata["turns"] = json!(turns);
    metadata
}

pub(crate) fn history_meta(page: &HistoryPage) -> Value {
    let mut meta = entry(&page.session);
    meta["connected"] = json!(false);
    meta["status"] = json!("notLoaded");
    meta["requests"] = json!([]);
    meta["queued"] = json!([]);
    meta["files"] = json!([]);
    meta["historyComplete"] = json!(!page.has_more);
    if let Some(usage) = page.context_usage {
        meta["contextUsage"] = json!(usage);
    }
    meta
}

pub(crate) fn history_row(row: &HistoryRow) -> Value {
    let (kind, role) = match row.role {
        HistoryRole::User => ("userMessage", "user"),
        HistoryRole::Assistant => ("agentMessage", "assistant"),
        HistoryRole::Activity => ("reasoning", "activity"),
    };
    let mut value = json!({"id":row.id,"kind":kind,"role":role,"text":row.text,"key":row.key,
                "turnId":row.turn_id,"order":row.order,"version":row.version,
                "truncated":row.truncated,
                "attachments":[]});
    if let Some(phase) = row.phase {
        value["phase"] = json!(phase);
    }
    if let (Some(chars), Some(hash)) = (row.body_chars, &row.body_hash) {
        value["bodyChars"] = json!(chars);
        value["bodyHash"] = json!(hash);
    }
    if let Some(timestamp) = &row.context.timestamp {
        value["timestamp"] = json!(timestamp);
    }
    if let Some(started) = &row.context.started_at {
        value["turnStartedAt"] = json!(started);
    }
    if let Some(completed) = &row.context.completed_at {
        value["turnCompletedAt"] = json!(completed);
    }
    if let Some(outcome) = row.context.outcome {
        value["turnStatus"] = json!(outcome);
    }
    if value["role"] == "assistant" || (row.activity.is_none() && value["kind"] == "reasoning") {
        value["model"] = json!(row.context.model);
        value["effort"] = json!(row.context.effort);
    }
    if let Some(activity) = &row.activity {
        merge_activity_wire(&mut value, activity);
    }
    value
}

pub fn history_page(page: &HistoryPage) -> Value {
    let meta = history_meta(page);
    let rows = page
        .rows
        .iter()
        .map(|row| {
            let mut value = history_row(row);
            value["historyCursor"] = json!(row.cursor);
            value["detailCursor"] = json!(row.cursor);
            value
        })
        .collect::<Vec<_>>();
    json!({"epoch":page.epoch,"sequence":0,"rows":rows,"hasMore":page.has_more,"before":page.before,
           "meta":meta,"files":[],"reset":page.reset})
}

fn activity_wire(id: &str, activity: &Activity) -> Value {
    let mut value = json!({"id":id,"kind":activity.kind,"role":"activity","title":activity.title,
        "text":activity.text,"status":activity.status});
    merge_activity_wire(&mut value, activity);
    value
}

fn merge_activity_wire(value: &mut Value, activity: &Activity) {
    value["kind"] = json!(activity.kind);
    value["role"] = json!("activity");
    value["title"] = json!(activity.title);
    value["text"] = json!(if activity.output.is_empty() {
        activity.text.clone()
    } else if activity.text.is_empty() {
        activity.output.clone()
    } else {
        format!("{}\n\n{}", activity.text, activity.output)
    });
    if !activity.output.is_empty() {
        value["output"] = json!(activity.output);
        value["activityInputLength"] = json!(activity.text.chars().count());
        value["activityOutputOffset"] = json!(activity.text.chars().count() + 2);
    }
    if let Some(exit_code) = activity.exit_code {
        value["exitCode"] = json!(exit_code);
    }
    if let Some(status) = &activity.status {
        value["status"] = json!(status);
    }
    if let Some(tool_name) = &activity.tool_name {
        value["toolName"] = json!(tool_name);
    }
    if let Some(activity_type) = &activity.activity_type {
        value["activityType"] = json!(activity_type);
    }
    if !activity.activity_files.is_empty() {
        value["activityFiles"] = json!(activity.activity_files);
    }
    if !activity.command_actions.is_empty() {
        value["commandActions"] = json!(activity.command_actions);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use bridge_domain::{Activity, ActivityFile, CommandAction, HistoryRow, Source};
    use uuid::Uuid;

    #[test]
    fn session_access_identifies_the_rust_gateway() {
        let session = Session {
            id: Uuid::new_v4(),
            title: "CLI session".into(),
            cwd: "/workspace".into(),
            source: Source::Cli,
            model_provider: "openai".into(),
            updated_at: 0,
        };

        let entry = entry(&session);

        assert_eq!(entry["access"]["gateway"], "rust");
        assert_eq!(entry["access"]["source"], "cli");
        assert_eq!(entry["access"]["readOnly"], true);
    }

    #[test]
    fn history_page_projects_reasoning_as_collapsed_activity() {
        let session = Session {
            id: Uuid::new_v4(),
            title: "CLI session".into(),
            cwd: "/workspace".into(),
            source: Source::Cli,
            model_provider: "openai".into(),
            updated_at: 0,
        };
        let value = history_page(&HistoryPage {
            session,
            rollout_id: None,
            context_usage: None,
            rows: vec![HistoryRow {
                key: "key".into(),
                id: "reasoning".into(),
                turn_id: "turn".into(),
                role: HistoryRole::Activity,
                phase: None,
                context: Default::default(),
                text: "summary".into(),
                version: "version".into(),
                order: 1,
                cursor: "cursor".into(),
                truncated: false,
                body_chars: None,
                body_hash: None,
                images: vec![],
                activity: None,
            }],
            epoch: "epoch".into(),
            before: None,
            has_more: false,
            reset: false,
        });

        assert_eq!(value["rows"][0]["role"], "activity");
        assert_eq!(value["rows"][0]["kind"], "reasoning");
        assert_eq!(value["rows"][0]["text"], "summary");
    }

    #[test]
    fn full_history_projects_reasoning_as_collapsed_activity() {
        let session = Session {
            id: Uuid::new_v4(),
            title: "CLI session".into(),
            cwd: "/workspace".into(),
            source: Source::Cli,
            model_provider: "openai".into(),
            updated_at: 0,
        };
        let value = view(&History {
            session,
            turns: vec![bridge_domain::Turn {
                id: "turn".into(),
                items: vec![Message::ReasoningMessage {
                    id: "reasoning".into(),
                    text: "summary".into(),
                }],
            }],
            has_more: false,
        });

        let message = &value["turns"][0]["messages"][0];
        assert_eq!(message["role"], "activity");
        assert_eq!(message["kind"], "reasoning");
        assert_eq!(message["text"], "summary");
    }

    #[test]
    fn activity_wire_keeps_typed_fields_and_omits_unprojected_body() {
        let session = Session {
            id: Uuid::new_v4(),
            title: "CLI session".into(),
            cwd: "/workspace".into(),
            source: Source::Cli,
            model_provider: "openai".into(),
            updated_at: 0,
        };
        let value = view(&History {
            session,
            turns: vec![bridge_domain::Turn {
                id: "turn".into(),
                items: vec![Message::ActivityMessage {
                    id: "command".into(),
                    activity: Activity {
                        kind: "commandExecution".into(),
                        title: "执行命令".into(),
                        text: "echo ok".into(),
                        output: "done".into(),
                        exit_code: Some(0),
                        status: Some("completed".into()),
                        tool_name: None,
                        activity_type: None,
                        activity_files: Vec::new(),
                        command_actions: vec![CommandAction {
                            action_type: Some("read".into()),
                        }],
                    },
                }],
            }],
            has_more: false,
        });

        let message = &value["turns"][0]["messages"][0];
        assert_eq!(message["kind"], "commandExecution");
        assert_eq!(message["role"], "activity");
        assert_eq!(message["text"], "echo ok\n\ndone");
        assert_eq!(message["activityInputLength"], 7);
        assert_eq!(message["activityOutputOffset"], 9);
        assert_eq!(message["commandActions"][0]["type"], "read");
        assert!(!message.to_string().contains("metadata"));

        let page = history_page(&HistoryPage {
            rollout_id: None,
            context_usage: None,
            session: Session {
                id: Uuid::new_v4(),
                title: "CLI session".into(),
                cwd: "/workspace".into(),
                source: Source::Cli,
                model_provider: "openai".into(),
                updated_at: 0,
            },
            rows: vec![HistoryRow {
                key: "key".into(),
                id: "patch".into(),
                turn_id: "turn".into(),
                role: HistoryRole::Activity,
                phase: None,
                context: Default::default(),
                text: "src/main.rs".into(),
                version: "version".into(),
                order: 1,
                cursor: "cursor".into(),
                truncated: false,
                body_chars: None,
                body_hash: None,
                images: vec![],
                activity: Some(Activity {
                    kind: "fileChange".into(),
                    title: "文件变更".into(),
                    text: "src/main.rs".into(),
                    output: String::new(),
                    exit_code: None,
                    status: Some("completed".into()),
                    tool_name: None,
                    activity_type: Some("file-edit".into()),
                    activity_files: vec![ActivityFile {
                        path: "src/main.rs".into(),
                        added: 1,
                        removed: 1,
                    }],
                    command_actions: Vec::new(),
                }),
            }],
            epoch: "epoch".into(),
            before: None,
            has_more: false,
            reset: false,
        });
        assert_eq!(page["rows"][0]["kind"], "fileChange");
        assert_eq!(page["rows"][0]["activityFiles"][0]["added"], 1);
        assert!(page["rows"][0].get("diff").is_none());
    }
}
