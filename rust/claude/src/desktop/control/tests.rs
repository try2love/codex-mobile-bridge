use super::*;
use crate::desktop::Read;

struct Native {
    row: Value,
    account: Value,
    commands: Value,
    methods: Vec<String>,
    writes: Vec<Value>,
}

impl Connector for Native {
    fn account_kind(&self) -> Option<&str> {
        Some("official")
    }

    fn supports(&self, _: &str, method: &str) -> bool {
        self.methods.iter().any(|s| s == method)
    }

    fn call(&mut self, surface: &str, method: &str, args: Value) -> Result<Value> {
        ensure!(self.supports(surface, method));
        match (surface, method) {
            ("code", "mobileList") => Ok(json!({"code":[],"cowork":[self.row]})),
            ("code", "mobileAccount") => Ok(self.account.clone()),
            ("cowork", "mobileDetail") => {
                Ok(json!({"session":self.row,"transcript":[],"history":{"hasMore":false}}))
            }
            ("cowork", "getSession") => {
                ensure!(args == json!(["native"]));
                Ok(self.row.clone())
            }
            ("cowork", "getSupportedCommands") => {
                ensure!(args == json!([{"sessionId":"native"}]));
                Ok(self.commands.clone())
            }
            _ => bail!("unexpected read {method}"),
        }
    }
}

impl Native {
    fn run(&mut self, library: &mut Library, action: &str, value: Value) -> Result<Value> {
        let request = Control::parse(action, value)?;
        library.control(self, request, |native, change| {
            let (surface, method, args) = change.into_parts();
            native.writes.push(json!([surface, method, args]));
            Ok(Value::Null)
        })
    }
}

fn connected() -> Result<(Native, Library, Value)> {
    let mut app = Native {
        row: json!({"sessionId":"native","cwd":"/vm/project","originCwd":"D:/project","userSelectedFolders":["D:/project"],
            "isRunning":false,"isArchived":false,"permissionMode":"default","pendingToolPermissions":[]}),
        account: json!({"provider":"claude","readOnly":true,"canManage":false,"current":{"kind":"official"}}),
        commands: json!([]),
        writes: vec![],
        methods: [
            "getAll",
            "mobileList",
            "mobileAccount",
            "mobileDetail",
            "mobileTranscriptWindow",
            "getSession",
            "getSupportedCommands",
            "sendMessage",
            "stop",
            "respondToToolPermission",
        ]
        .into_iter()
        .map(String::from)
        .collect(),
    };
    let mut library = Library::default();
    let list = library.read(&mut app, Read::List)?;
    let id = &list["sessions"][0]["id"];
    let page = library.read(
        &mut app,
        Read::Detail {
            id: id.as_str().unwrap().into(),
            before: None,
            limit: 1,
        },
    )?;
    assert_eq!(page["capabilities"]["send"], false);
    let owner = app.run(
        &mut library,
        "claudeSessionResume",
        json!({"id":id,"operationId":Uuid::new_v4(),
        "profileIdentity":page["profileIdentity"],"sessionGuard":page["sessionGuard"]}),
    )?;
    assert!(app.writes.is_empty());
    Ok((app, library, owner))
}

#[test]
fn cowork_requires_the_same_owner_account_paths_and_idle_state() -> Result<()> {
    for (key, changed) in [
        ("cwd", json!("/other")),
        ("originCwd", json!("D:/other")),
        ("userSelectedFolders", json!(["D:/other"])),
        ("permissionMode", json!("plan")),
        ("sessionId", json!("other")),
        ("isRunning", Value::Null),
        ("isArchived", json!(true)),
        ("pendingToolPermissions", Value::Null),
    ] {
        let (mut app, mut library, owner) = connected()?;
        let send = json!({"id":owner["id"],"operationId":Uuid::new_v4(),"ownerGeneration":owner["ownerGeneration"],"text":"hello"});
        let old = app.row[key].take();
        app.row[key] = changed;
        assert!(
            app.run(&mut library, "claudeSessionSend", send.clone())
                .is_err(),
            "{key}"
        );
        app.row[key] = old;
        assert!(app.run(&mut library, "claudeSessionSend", send).is_err());
        assert!(app.writes.is_empty());
    }
    let (mut app, mut library, owner) = connected()?;
    let op = Uuid::new_v4();
    let send = json!({"id":owner["id"],"operationId":op,"ownerGeneration":owner["ownerGeneration"],"text":"hello"});
    app.run(&mut library, "claudeSessionSend", send.clone())?;
    app.row["isRunning"] = json!(true);
    assert!(
        app.run(&mut library, "claudeSessionSend", send.clone())
            .is_err()
    );
    app.run(&mut library,"claudeSessionStop",json!({"id":owner["id"],"operationId":Uuid::new_v4(),"ownerGeneration":owner["ownerGeneration"]}))?;
    app.row["isRunning"] = json!(false);
    app.account["current"] = json!({"kind":"api"});
    app.account["status"] = json!("ready");
    assert!(app.run(&mut library, "claudeSessionSend", send).is_err());
    assert_eq!(
        app.writes,
        vec![
            json!(["cowork", "sendMessage", ["native", "hello", null, null, op]]),
            json!(["cowork", "stop", ["native"]])
        ]
    );
    Ok(())
}

#[test]
fn desktop_skill_send_rechecks_the_selected_sessions_commands() -> Result<()> {
    let (mut app, mut library, owner) = connected()?;
    let identity = json!({"id":owner["id"],"ownerGeneration":owner["ownerGeneration"]});
    app.commands = json!([
        {"name":"compact","builtin":true,"userInvocable":true,"description":"Builtin"},
        {"name":"hidden","userInvocable":false,"description":"Private"},
        {"name":"plugin:review","userInvocable":true,"description":"Review"},
    ]);
    let catalog = app.run(&mut library, "claudeSessionSkills", identity.clone())?;
    assert_eq!(catalog["skills"].as_array().unwrap().len(), 1);
    assert_eq!(catalog["skills"][0]["id"], "plugin:review");
    let op = Uuid::new_v4();
    let mut message = identity;
    message["operationId"] = json!(op);
    message["plugins"] = json!(["plugin:review"]);
    message["text"] = json!("changes");
    let available = app.commands.take();
    app.commands = json!([]);
    assert!(
        app.run(&mut library, "claudeSessionSend", message.clone())
            .is_err()
    );
    assert!(app.writes.is_empty());
    app.commands = available;
    app.run(&mut library, "claudeSessionSend", message)?;
    assert_eq!(
        app.writes,
        vec![json!([
            "cowork",
            "sendMessage",
            ["native", "/plugin:review changes", null, null, op]
        ])]
    );
    Ok(())
}

#[test]
fn changed_approval_input_and_shadowed_command_cannot_be_dispatched() -> Result<()> {
    let (mut app, mut library, owner) = connected()?;
    let identity = json!({"id":owner["id"],"ownerGeneration":owner["ownerGeneration"]});
    let compact = json!({"id":owner["id"],"ownerGeneration":owner["ownerGeneration"],"operationId":Uuid::new_v4(),"sessionGuard":owner["sessionGuard"]});
    let current = json!({"name":"compact","userInvocable":true,"builtin":true});
    assert!(has_compact(&json!([current])));
    for commands in [
        json!([{"name":"compact"}]),
        json!([{"name":"compact","userInvocable":true,
            "description":"Free up context by summarizing the conversation so far",
            "argumentHint":"<optional custom summarization instructions>"}]),
        json!([{"name":"compact","userInvocable":true,"user_invocable":true,"builtin":true}]),
        json!([current, {"name":" COMPACT "}]),
        json!([current, "compact"]),
        json!([{"name":"compact","userInvocable":true,"builtin":false}]),
        json!([{"name":"compact","userInvocable":true,"builtin":true},{"name":"compact"}]),
    ] {
        app.commands = commands;
        assert!(
            app.run(&mut library, "claudeSessionCompact", compact.clone())
                .is_err()
        );
    }
    app.row["pendingToolPermissions"] =
        json!([{"requestId":"one","toolName":"Read","input":{"file":"one"}}]);
    let approval = app.run(&mut library, "claudeSessionApprovals", identity)?;
    app.row["pendingToolPermissions"][0]["input"]["file"] = json!("two");
    let reply = json!({"id":owner["id"],"ownerGeneration":owner["ownerGeneration"],"operationId":Uuid::new_v4(),
        "response":{"requestId":approval["requests"][0]["id"],"decision":"accept"}});
    assert!(
        app.run(&mut library, "claudeSessionRespond", reply)
            .is_err()
    );
    assert!(app.writes.is_empty());
    Ok(())
}
