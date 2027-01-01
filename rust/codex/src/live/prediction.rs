//! An explicit sample uses the joined CLI's own context. Nothing in this module
//! can open a connection, resume a thread, submit a turn or execute a tool.
mod account;
mod signals;

use super::{LiveCodexThread, LiveSession, Source};
use crate::catalog::{valid_effort, valid_model_id};
use anyhow::{Context, Result, ensure};
use bridge_domain::suggestion;
use serde_json::{Value, json};
use sha2::{Digest, Sha256};
use std::time::Duration;
use uuid::Uuid;

pub use account::NativeConfig;
pub(super) use signals::Monitor;

const CHANGED: &str = "账号、会话或回合已变化，请重新打开建议设置";
const INVALID: &str = "输入建议设置无效";

#[derive(Clone, PartialEq, Eq)]
pub struct Target {
    pub account: String,
    pub turn: String,
    pub revision: [u8; 32],
    model: String,
    login: [u8; 32],
}

pub struct Settings {
    prompt: String,
    model: String,
    effort: String,
}

impl Settings {
    pub fn custom(instructions: &str, model: String, effort: String) -> Result<Self> {
        Ok(Self {
            prompt: suggestion::prompt(instructions).context(INVALID)?,
            model,
            effort,
        })
    }

    fn params(&self, thread: Uuid, turn: &str) -> Value {
        let mut params = json!({"threadId":thread,"expectedTurnId":turn,
            "turnTrigger":"mobile_composer_suggestion","disableMcp":true,"prompt":self.prompt});
        if !self.model.is_empty() {
            params["model"] = json!(self.model);
        }
        if !self.effort.is_empty() {
            params["effort"] = json!(self.effort);
        }
        params
    }
}

fn completed(thread: &Value) -> Option<&str> {
    if !super::can_start_turn(thread)
        || thread.get("requests").is_some()
        || thread.get("pendingRequests").is_some()
        || thread["collaborationMode"]["mode"] == "plan"
        || thread["goal"]["status"] == "active"
    {
        return None;
    }
    let turn = thread["turns"].as_array()?.last()?;
    let id = turn["id"].as_str()?;
    (turn["status"] == "completed" && id.len() <= 128 && super::valid_codex_turn_id(id))
        .then_some(id)
}

#[derive(serde::Deserialize)]
#[serde(deny_unknown_fields)]
struct Response {
    suggestion: Option<String>,
}

fn parse_sample(result: &Value, turn: &str) -> Option<String> {
    if result["sourceTurnId"] != turn {
        return None;
    }
    let text = result["text"].as_str()?;
    if text.len() > 8192 {
        return None;
    }
    let parsed = serde_json::from_str::<Response>(text).ok()?;
    suggestion::draft(&parsed.suggestion?).map(str::to_owned)
}

impl LiveCodexThread {
    async fn prediction_identity(&self) -> Result<account::Account> {
        ensure!(
            self.owner.thread.source == Source::Cli && self.prediction.enabled(),
            CHANGED
        );
        self.owner().await?;
        self.sample_account().await
    }

    pub async fn joined_account(&self) -> Result<String> {
        ensure!(
            matches!(self.owner.thread.source, Source::Cli | Source::Ide),
            CHANGED
        );
        self.owner().await?;
        Ok(self.sample_account().await?.scope)
    }

    // A busy turn has no prediction, but still owns its unsent draft.
    pub async fn prediction_view(&self, idle: bool) -> Result<(String, Option<Target>)> {
        let account = self.prediction_identity().await?;
        let target = if idle {
            self.sample_target(&account).await.ok()
        } else {
            None
        };
        Ok((account.scope, target))
    }

    pub async fn prediction_target(&self) -> Result<Target> {
        let account = self.prediction_identity().await?;
        self.sample_target(&account).await
    }

    async fn sample_target(&self, account: &account::Account) -> Result<Target> {
        let _operation = self.operation.lock().await;
        let timeout = Duration::from_secs(5);
        let thread = self.read_with_latest().await?;
        let model = thread["model"]
            .as_str()
            .filter(|m| valid_model_id(m))
            .context(CHANGED)?
            .to_owned();
        let turn = completed(&thread).context(CHANGED)?;
        super::check_inactive_goal(&self.client, self.thread_id(), timeout).await?;
        ensure!(self.pending_approvals().is_empty(), CHANGED);
        let generation = self.prediction.revision(turn).context(CHANGED)?;
        let identity = (
            &self.owner,
            turn,
            &model,
            &thread["reasoningEffort"],
            &account.scope,
            account.image,
            generation,
        );
        Ok(Target {
            turn: turn.to_owned(),
            revision: Sha256::digest(serde_json::to_vec(&identity)?).into(),
            model,
            account: account.scope.clone(),
            login: account.image,
        })
    }

    async fn check_sample(&self, target: &Target) -> Result<account::Account> {
        self.owner().await?;
        let account = self.verify_sample_login(target).await?;
        ensure!(self.sample_target(&account).await? == *target, CHANGED);
        Ok(account)
    }

    pub async fn sample_draft(
        &self,
        target: &Target,
        settings: Settings,
        authorized: impl Fn() -> bool,
    ) -> Result<Option<String>> {
        ensure!(authorized(), CHANGED);
        if !settings.model.is_empty() || !settings.effort.is_empty() {
            let model = if settings.model.is_empty() {
                &target.model
            } else {
                &settings.model
            };
            ensure!(valid_model_id(model), INVALID);
            let catalog = self.model_catalog().await?;
            let selected = catalog
                .models
                .iter()
                .find(|entry| entry.id == *model)
                .context(INVALID)?;
            ensure!(
                settings.effort.is_empty()
                    || (self.owner.thread.provider == "openai"
                        && valid_effort(&settings.effort)
                        && selected.efforts.contains(&settings.effort)),
                INVALID
            );
        }
        self.check_sample(target).await?;
        ensure!(authorized(), CHANGED);
        // Do not hold the operation gate during inference. A stop, approval or
        // new turn must proceed immediately and invalidates this result.
        let result = self
            .client
            .request(
                self.owner.proxy_generation,
                "thread/sample",
                settings.params(self.thread_id(), &target.turn),
                Duration::from_secs(25),
                None,
            )
            .await
            .map_err(|_| anyhow::anyhow!("暂时无法生成输入建议"))?;
        ensure!(authorized(), CHANGED);
        self.check_sample(target).await?;
        ensure!(authorized(), CHANGED);
        Ok(parse_sample(&result, &target.turn))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn source_is_only_the_latest_completed_idle_turn() {
        let row = json!({"canAcceptDirectInput":true,"status":{"type":"idle"},"turns":[{"status":"completed","id":"a"}]});
        assert_eq!(completed(&row), Some("a"));
        for patch in [
            json!({"status":{"type":"idle","activeFlags":["waitingOnApproval"]}}),
            json!({"requests":[{}]}),
            json!({"goal":{"status":"active"}}),
            json!({"collaborationMode":{"mode":"plan"}}),
            json!({"canAcceptDirectInput":false}),
            json!({"turns":[{"status":"completed","id":"a"},{"status":"interrupted","id":"b"}]}),
        ] {
            let mut changed = row.clone();
            changed
                .as_object_mut()
                .unwrap()
                .extend(patch.as_object().unwrap().clone());
            assert!(completed(&changed).is_none());
        }
    }

    #[test]
    fn manual_sample_is_not_a_turn_or_native_prediction() -> Result<()> {
        let settings = Settings::custom("test", String::new(), String::new())?;
        let id = Uuid::new_v4();
        let params = settings.params(id, "a");
        assert_eq!(
            params,
            json!({"threadId":id,"expectedTurnId":"a","prompt":settings.prompt,
            "disableMcp":true,"turnTrigger":"mobile_composer_suggestion"})
        );
        let result =
            |text: &str| json!({"sourceTurnId":"a","text":json!({"suggestion":text}).to_string()});
        assert_eq!(
            parse_sample(&result(" 下一步呢 "), "a").as_deref(),
            Some("下一步呢")
        );
        assert!(parse_sample(&result("old"), "b").is_none());
        for text in ["/approve", "a\nb", "\u{202e}", ""] {
            assert!(parse_sample(&result(text), "a").is_none());
        }
        Ok(())
    }
}
