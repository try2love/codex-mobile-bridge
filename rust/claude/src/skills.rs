//! A skill name is meaningful only inside the process that advertised it.
use anyhow::{Result, ensure};
use serde::{Deserialize, Serialize};
use serde_json::Value;
use std::collections::{BTreeMap, HashSet};
use uuid::Uuid;

#[derive(Clone, Debug, Serialize, Deserialize, PartialEq, Eq)]
#[serde(deny_unknown_fields)]
pub struct Skill {
    pub id: String,
    pub name: String,
    pub description: String,
    pub kind: String,
    pub selectable: bool,
}

fn valid_name(name: &str) -> bool {
    name.len() <= 128
        && name
            .as_bytes()
            .first()
            .is_some_and(u8::is_ascii_alphanumeric)
        && name
            .bytes()
            .all(|c| c.is_ascii_alphanumeric() || b"_.:/-".contains(&c))
        && !matches!(
            name.to_ascii_lowercase().as_str(),
            "color"
                | "cost"
                | "stats"
                | "usage"
                | "remote-control"
                | "rc"
                | "clear"
                | "compact"
                | "exit"
                | "quit"
                | "logout"
                | "login"
                | "reset"
                | "plugin"
                | "plugins"
                | "config"
                | "rename"
                | "reload-skills"
                | "reload-plugins"
        )
}

pub fn validate_message(text: &str, plugins: &[String]) -> Result<()> {
    match plugins {
        [] => crate::control::validate_text(text),
        [name] if valid_name(name) => {
            ensure!(
                !text.contains('\0') && name.len() + 2 + text.chars().count() <= 20_000,
                "Claude Skill 消息无效或过长"
            );
            Ok(())
        }
        _ => anyhow::bail!("Claude 每条消息只能调用一个有效的 Skill"),
    }
}

pub(crate) fn builtin_compact(commands: &Value) -> Option<&Value> {
    let mut matches = commands.as_array()?.iter().filter(|item| {
        item.as_str()
            .or_else(|| item["name"].as_str())
            .is_some_and(|name| name.trim().eq_ignore_ascii_case("compact"))
    });
    let command = matches.next()?;
    (matches.next().is_none()
        && command["name"] == "compact"
        && command["builtin"] == true
        && command.get("user_invocable").is_none())
    .then_some(command)
}

pub(crate) fn catalog(commands: &Value, desktop: bool) -> Option<Vec<Skill>> {
    let commands = commands.as_array()?;
    if commands.len() > 4096 {
        return None;
    }
    let mut seen = HashSet::new();
    let mut skills = BTreeMap::new();
    for item in commands {
        let name = item.get("name")?.as_str()?;
        let key = name.to_ascii_lowercase();
        if !seen.insert(key.clone()) {
            skills.remove(&key);
            continue;
        }
        if !valid_name(name)
            || item.get("builtin").is_some_and(|v| v != false)
            || item.get("user_invocable").is_some()
            || ["hidden", "disabled", "hostLineRunsOwn"]
                .iter()
                .any(|field| item.get(field).is_some_and(|v| v != false))
            || ["enabled", "selectable", "userInvocable"]
                .iter()
                .any(|field| item.get(field).is_some_and(|v| v != true))
        {
            continue;
        }
        // The signed Desktop connector projects userInvocable. The native CLI
        // reports argumentHint and omits commands that are private to the model.
        if (desktop && item["userInvocable"] != true)
            || (!desktop && !item["argumentHint"].is_string())
        {
            continue;
        }
        let Some(description) = item["description"].as_str() else {
            continue;
        };
        if description.len() > 16 * 1024 || description.contains('\0') {
            continue;
        }
        skills.insert(
            key,
            Skill {
                id: name.to_owned(),
                name: name.to_owned(),
                description: description.to_owned(),
                kind: "skill".into(),
                selectable: true,
            },
        );
    }
    Some(skills.into_values().collect())
}

pub(crate) fn updated(event: &Value, session: Uuid) -> Option<Vec<Skill>> {
    let id = Uuid::parse_str(event["uuid"].as_str()?).ok()?;
    if id.is_nil() || Uuid::parse_str(event["session_id"].as_str()?).ok()? != session {
        return None;
    }
    catalog(&event["commands"], false)
}

pub(crate) fn invocation(skills: &[Skill], name: &str, text: &str) -> Option<String> {
    if !skills.iter().any(|item| item.id == name) {
        return None;
    }
    Some(if text.trim().is_empty() {
        format!("/{name}")
    } else {
        format!("/{name} {text}")
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn a_native_command_update_invalidates_removed_or_unverified_selections() {
        let session = Uuid::new_v4();
        let mut update = json!({"session_id":session, "uuid":Uuid::new_v4(), "commands":[
            {"name":"other", "description":"New command", "argumentHint":""}
        ]});
        let active = updated(&update, session).unwrap();
        assert!(invocation(&active, "removed", "").is_none());
        assert_eq!(invocation(&active, "other", "").as_deref(), Some("/other"));
        assert!(updated(&update, Uuid::new_v4()).is_none());
        update["commands"] = json!([]);
        assert!(updated(&update, session).unwrap().is_empty());
        update["commands"] = json!(["other"]);
        assert!(updated(&update, session).is_none());
    }

    #[test]
    fn only_unique_current_user_commands_are_offered() {
        let mut rows = Vec::new();
        for (name, extra) in [
            ("plugin:sample", json!({"path":"private"})),
            ("old", json!({"user_invocable":true})),
            ("hidden", json!({"hidden":true})),
            ("disabled", json!({"enabled":false})),
            ("model", json!({"userInvocable":false})),
            ("notable", json!({"selectable":false})),
            ("internal", json!({"builtin":true})),
            ("compact", json!({})),
            ("shadow", json!({})),
            ("SHADOW", json!({"builtin":true})),
            ("bad name", json!({})),
        ] {
            let mut item = json!({"name":name,"description":"sample","argumentHint":""});
            item.as_object_mut()
                .unwrap()
                .extend(extra.as_object().unwrap().clone());
            rows.push(item);
        }
        let skills = catalog(&json!(rows), false).unwrap();
        assert_eq!(skills.len(), 1);
        assert!(!json!(skills).to_string().contains("private"));
        assert_eq!(
            invocation(&skills, "plugin:sample", "hello").unwrap(),
            "/plugin:sample hello"
        );
        assert_eq!(
            invocation(&skills, "plugin:sample", "").unwrap(),
            "/plugin:sample"
        );
        assert!(invocation(&skills, "shadow", "").is_none());
        assert!(validate_message("", &["one".into(), "two".into()]).is_err());
        assert!(catalog(&json!(["legacy"]), false).is_none());
    }
}
