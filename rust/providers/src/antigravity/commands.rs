//! Keep native command metadata on the verified language-service connection.
//! A browser can choose an ID, never supply the native slashCommand.info.
use anyhow::{Context, Result, ensure};
use base64::{Engine, engine::general_purpose::STANDARD};
use bridge_domain::{AntigravityModel, UploadedAttachment, WorkspaceReference};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use sha2::{Digest, Sha256};
use std::collections::HashSet;

const SYSTEM: [&str; 9] = [
    "goal", "compact", "schedule", "browser", "plan", "grill-me", "teamwork", "learn", "boost",
];

#[derive(Clone, Copy, Default, Deserialize, Serialize, PartialEq, Eq)]
#[serde(rename_all = "lowercase")]
pub enum WorkMode {
    #[default]
    Default,
    Plan,
    Goal,
}

pub struct Commands(Vec<Command>);
struct Command {
    info: Value,
    name: String,
    title: String,
    description: String,
    category: &'static str,
}

pub struct PreparedMessage {
    pub(super) session: String,
    pub(super) items: Vec<Value>,
    pub(super) media: Vec<Value>,
    files_digest: Option<[u8; 32]>,
    pub(super) selection: Option<AntigravityModel>,
}

#[derive(Default)]
pub struct MessageFiles {
    pub uploads: Vec<UploadedAttachment>,
    pub references: Vec<WorkspaceReference>,
    media: Vec<Value>,
}

impl MessageFiles {
    // The upload store passes the same bounded, digest-verified bytes that
    // supplied the MIME type. Never accept a data URL from the browser.
    pub fn inline_image(&mut self, attachment: &UploadedAttachment, bytes: &[u8]) {
        if let Some(mime) = &attachment.image_mime {
            self.media.push(
                json!({"mime_type":mime,"inline_data":STANDARD.encode(bytes),
                "description":attachment.name,"display_name":attachment.name}),
            );
        }
    }

    pub fn digest(&self) -> Result<Option<[u8; 32]>> {
        if self.uploads.is_empty() && self.references.is_empty() {
            return Ok(None);
        }
        let bytes = serde_json::to_vec(&(&self.uploads, &self.references))?;
        Ok(Some(Sha256::digest(bytes).into()))
    }

    fn prompt(&self, text: &str) -> Result<String> {
        let mut prompt = text.trim().to_string();
        let mut first = true;
        for upload in self.uploads.iter().filter(|file| file.image_mime.is_none()) {
            let path = &upload.path;
            ensure!(
                std::path::Path::new(path).is_absolute()
                    && !path.chars().any(|c| c == '"' || c.is_control()),
                "上传文件路径无效"
            );
            if !prompt.is_empty() {
                prompt.push_str(if first { "\n\n" } else { "\n" });
            }
            first = false;
            if path.chars().any(char::is_whitespace) {
                prompt.push_str(&format!("@\"{path}\""));
            } else {
                prompt.push_str(&format!("@{path}"));
            }
        }
        Ok(prompt)
    }

    fn insert_references(&self, items: &mut Vec<Value>) -> Result<()> {
        if self.references.is_empty() {
            return Ok(());
        }
        let tail = if items.last().is_some_and(|item| item["text"].is_string()) {
            items.pop()
        } else {
            None
        };
        for entry in &self.references {
            ensure!(matches!(entry.kind.as_str(), "file" | "directory"));
            let uri = url::Url::from_file_path(&entry.path)
                .map_err(|_| anyhow::anyhow!("项目引用无效"))?;
            items.push(json!({"item":{(entry.kind.as_str()):{"absolute_uri":uri.as_str()}}}));
        }
        if let Some(item) = tail
            && let Some(text) = item["text"].as_str().filter(|s| !s.is_empty())
        {
            items.push(if text.starts_with(char::is_whitespace) {
                item
            } else {
                json!({"text":format!(" {text}")})
            });
        }
        Ok(())
    }
}

fn prefix(text: &str) -> Option<(&str, &str)> {
    let text = text.strip_prefix('/')?;
    let index = text.find([' ', '\n', '\r', '\t']).unwrap_or(text.len());
    let (name, rest) = text.split_at(index);
    (!name.is_empty()
        && name
            .bytes()
            .all(|c| c.is_ascii_alphanumeric() || matches!(c, b'-' | b'_')))
    .then_some((name, rest))
}

pub fn needs_commands(text: &str, plugins: &[String], mode: WorkMode) -> bool {
    !plugins.is_empty() || mode != WorkMode::Default || prefix(text.trim()).is_some()
}

impl Commands {
    pub(super) fn parse(value: Value) -> Result<Self> {
        let rows = value["commands"].as_array().context("原生指令列表不可用")?;
        ensure!(rows.len() <= 2048);
        let mut seen = HashSet::new();
        let mut commands = Vec::new();
        for row in rows {
            let info = &row["info"];
            let Some(name) = info["name"].as_str().filter(|s| {
                !s.is_empty()
                    && s.len() <= 256
                    && !s.contains(char::is_whitespace)
                    && !s.chars().any(char::is_control)
            }) else {
                continue;
            };
            let category = match info["type"].as_str() {
                Some("SLASH_COMMAND_TYPE_SYSTEM") => "system",
                Some("SLASH_COMMAND_TYPE_SKILL") => "skill",
                Some("SLASH_COMMAND_TYPE_WORKFLOW") => "workflow",
                _ => continue,
            };
            ensure!(seen.insert(name), "原生指令名称冲突");
            ensure!(info.to_string().len() <= 16 * 1024);
            let title = row["title"]
                .as_str()
                .map(str::trim)
                .filter(|s| !s.is_empty())
                .unwrap_or(name);
            let description = row["description"].as_str().unwrap_or_default().trim();
            commands.push(Command {
                info: info.clone(),
                name: name.into(),
                category,
                title: title.chars().take(256).collect(),
                description: description.chars().take(2048).collect(),
            });
        }
        Ok(Self(commands))
    }

    pub fn project(&self) -> Value {
        let commands=self.0.iter().map(|row|json!({"id":row.name,"name":row.title,"description":row.description,"category":row.category})).collect::<Vec<_>>();
        let skills=self.0.iter().filter(|row|row.category=="skill").map(|row|json!({"id":row.name,"name":row.title,"description":row.description,"selectable":true})).collect::<Vec<_>>();
        json!({"commands":commands,"skills":skills,"capabilities":{"skills":true,"multiSkills":true,"slashCommands":true}})
    }

    fn get(&self, name: &str) -> Option<&Command> {
        self.0.iter().find(|row| row.name == name)
    }

    fn system(&self, name: &str) -> Result<&Command> {
        self.get(name)
            .filter(|row| row.category == "system")
            .context("原生系统指令不可用")
    }

    fn items(&self, prompt: &str, plugins: &[String], mode: WorkMode) -> Result<Vec<Value>> {
        ensure!(plugins.len() <= 8);
        let mut items = Vec::new();
        let mut used = HashSet::new();
        let mut add = |command: &Command| {
            if used.insert(command.name.clone()) {
                items.push(json!({"item":{"slashCommand":{"info":command.info}}}));
            }
        };
        let mut text = prompt;
        let mut leading = false;
        if mode == WorkMode::Goal {
            ensure!(plugins.is_empty() && prompt.chars().count() <= 4000);
            add(self.system("goal")?);
        } else {
            if let Some((name, rest)) = prefix(prompt) {
                let command = if SYSTEM.contains(&name) {
                    Some(self.system(name)?)
                } else {
                    self.get(name)
                };
                if let Some(command) = command {
                    add(command);
                    text = rest;
                    leading = true;
                }
            }
            if mode == WorkMode::Plan && !leading {
                add(self.system("plan")?);
            }
            for skill in plugins {
                add(self
                    .get(skill)
                    .filter(|row| row.category == "skill")
                    .context("所选 Skill 已不可用")?);
            }
        }
        if !text.is_empty() {
            let separate = !leading && !items.is_empty();
            items.push(json!({"text":if separate {format!(" {text}")} else {text.into()}}));
        }
        Ok(items)
    }
}

impl PreparedMessage {
    pub(super) fn new(
        session: &str,
        text: &str,
        plugins: &[String],
        mode: WorkMode,
        selection: Option<AntigravityModel>,
        commands: Option<&Commands>,
        files: MessageFiles,
    ) -> Result<Self> {
        let files_digest = files.digest()?;
        ensure!(files_digest.is_none() || mode != WorkMode::Goal);
        ensure!(
            files.media.len()
                == files
                    .uploads
                    .iter()
                    .filter(|file| file.image_mime.is_some())
                    .count()
        );
        let text = files.prompt(text)?;
        ensure!(
            (!text.is_empty() || files_digest.is_some())
                && text.chars().count() <= 100_000
                && !text.contains('\0')
        );
        let mut items = if needs_commands(&text, plugins, mode) {
            commands
                .context("需要核验原生指令")?
                .items(&text, plugins, mode)?
        } else {
            vec![json!({"text":text})]
        };
        files.insert_references(&mut items)?;
        Ok(Self {
            session: session.to_owned(),
            media: files.media,
            files_digest,
            selection,
            items,
        })
    }

    pub fn files_digest(&self) -> Option<[u8; 32]> {
        self.files_digest
    }

    pub fn selection(&self) -> Option<&AntigravityModel> {
        self.selection.as_ref()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn native_commands_preserve_arguments_and_exclude_unverified_selections() -> Result<()> {
        let rows = json!({"commands":[
            {"info":{"name":"plan","type":"SLASH_COMMAND_TYPE_SYSTEM"}},
            {"info":{"name":"goal","type":"SLASH_COMMAND_TYPE_SYSTEM"}},
            {"info":{"name":"review","type":"SLASH_COMMAND_TYPE_SKILL","private":"native-only"}},
            {"info":{"name":"fix","type":"SLASH_COMMAND_TYPE_WORKFLOW"}}
        ]});
        let commands = Commands::parse(rows.clone())?;
        let public = commands.project();
        assert_eq!(public["skills"].as_array().unwrap().len(), 1);
        assert!(!public.to_string().contains("native-only"));
        let items = commands.items("/review  test", &["review".into()], WorkMode::Default)?;
        assert_eq!(items.len(), 2);
        assert_eq!(
            items[0]["item"]["slashCommand"]["info"]["private"],
            "native-only"
        );
        assert_eq!(items[1]["text"], "  test");
        let plan = commands.items("draft", &["review".into()], WorkMode::Plan)?;
        assert_eq!(plan[0]["item"]["slashCommand"]["info"]["name"], "plan");
        assert_eq!(plan[2]["text"], " draft");
        assert_eq!(
            commands.items("/fix", &[], WorkMode::Goal)?[1]["text"],
            " /fix"
        );
        assert!(commands.items("/compact", &[], WorkMode::Default).is_err());
        assert!(
            commands
                .items("text", &["fix".into()], WorkMode::Default)
                .is_err()
        );
        assert!(
            commands
                .items("text", &["review".into()], WorkMode::Goal)
                .is_err()
        );
        assert_eq!(
            commands.items("/path", &[], WorkMode::Default)?[0]["text"],
            "/path"
        );
        assert!(!needs_commands("/a/b", &[], WorkMode::Default));
        let mut duplicate = rows.clone();
        duplicate["commands"][0] = rows["commands"][1].clone();
        assert!(Commands::parse(duplicate).is_err());
        Ok(())
    }
}
