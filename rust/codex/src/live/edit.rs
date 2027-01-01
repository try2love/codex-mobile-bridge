//! A revert and its replacement are one operation. After the first native
//! write even a definite rejection of the second step is an unknown edit.
use super::{
    LiveCodexThread, TurnInput, can_start_turn, check_inactive_goal, fork::ForkPoint,
    validate_thread_identity,
};
use crate::{Codex, history::desktop_prompt, turns};
use anyhow::{Context, Result, ensure};
use bridge_app::{DispatchFailure, LiveSession};
use bridge_domain::{CodexOwnerIdentity, Delivery};
use serde_json::{Value, json};
use sha2::{Digest, Sha256};
use std::time::Duration;
use uuid::Uuid;

const READ: Duration = Duration::from_secs(5);
const WRITE: Duration = Duration::from_secs(30);

pub(super) fn check_input(input: &Value, hash: [u8; 32]) -> Result<()> {
    let mut text = None;
    for part in input.as_array().context("原消息缺少输入")? {
        match part["type"].as_str() {
            Some("text") => {
                let raw = part["text"].as_str().context("原消息文本无效")?;
                ensure!(text.replace(raw).is_none(), "原消息含多段文本");
            }
            Some("image") => ensure!(
                part["url"]
                    .as_str()
                    .is_some_and(|url| url.starts_with("data:image/")),
                "原图不可用"
            ),
            Some("localImage" | "skill" | "mention") => ensure!(
                part["path"].as_str().is_some_and(|s| !s.is_empty()),
                "原引用不可用"
            ),
            _ => anyhow::bail!("原消息含无法核对的输入"),
        }
    }
    let text = text.context("原消息没有文字")?;
    ensure!(
        <[u8; 32]>::from(Sha256::digest(text.as_bytes())) == hash,
        "原生输入与所选消息不符"
    );
    Ok(())
}

fn replace_text(input: &mut Value, replacement: &str) -> Result<()> {
    let part = input
        .as_array_mut()
        .and_then(|parts| parts.iter_mut().find(|item| item["type"] == "text"))
        .context("缺少可替换的文本")?;
    let original = part["text"].as_str().context("原消息文本无效")?;
    let (header, body) = desktop_prompt(original);
    let text = if header.is_empty() {
        replacement.to_owned()
    } else {
        // Keep exact CRLF, leading whitespace, file entries and instructions.
        let prefix = original
            .trim_end_matches(['\r', '\n'])
            .strip_suffix(body)
            .context("文件提示已变化")?;
        format!("{prefix}{replacement}")
    };
    ensure!(
        !replacement.trim().is_empty() && text.chars().count() <= 100_000,
        "替换文本长度无效"
    );
    *part = json!({"type":"text","text":text,"text_elements":[]});
    Ok(())
}

fn check_snapshot(thread: &Value, model: &str) -> Result<()> {
    ensure!(
        can_start_turn(thread)
            && thread["historyMode"] == "paginated"
            && thread["ephemeral"] == false
            && thread["model"] == model,
        "会话不再接受编辑"
    );
    Ok(())
}

impl LiveCodexThread {
    pub async fn edit_last_input(
        &self,
        expected: &CodexOwnerIdentity,
        account: &str,
        point: &ForkPoint,
        id: Uuid,
        replacement: &str,
        authorized: impl Fn() -> bool,
    ) -> Result<(), DispatchFailure> {
        let _operation = self.operation.lock().await;
        let thread = self.thread_id();
        let index = Codex::new(self.runtime.home().to_owned());
        let check = async || -> Result<()> {
            ensure!(
                self.joined_account().await? == account
                    && index.provenance(thread).await? == expected.thread,
                "编辑账号或来源已变化"
            );
            check_inactive_goal(&self.client, thread, READ).await?;
            ensure!(
                self.owner().await? == *expected
                    && self.pending_approvals().is_empty()
                    && authorized(),
                "编辑权限已变化"
            );
            Ok(())
        };
        let prepare = async {
            ensure!(
                expected == &self.owner && !id.is_nil() && !self.is_hosted() && authorized(),
                "编辑来源已变化"
            );
            let snapshot = self.read_thread().await?;
            let model = snapshot["model"]
                .as_str()
                .filter(|s| crate::catalog::valid_model_id(s))
                .context("模型未确认")?
                .to_owned();
            check_snapshot(&snapshot, &model)?;
            let head = turns::edit_head(&self.client, thread, point.turn()).await?;
            // 0.180.0 explicitly returns null for histories spanning a base
            // rollout. Bind both fresh native reads to the same local chain.
            let epoch = if head.revision.is_none() {
                Some(index.history_page(thread, None, 1).await?.epoch)
            } else {
                None
            };
            let mut input = point.input(&self.client, thread).await?;
            check().await?;
            let current = self.read_thread().await?;
            check_snapshot(&current, &model)?;
            ensure!(
                snapshot["path"].is_string() && current["path"] == snapshot["path"],
                "原生历史文件已变化"
            );
            if let Some(epoch) = epoch {
                ensure!(
                    point.input(&self.client, thread).await? == input
                        && index.history_page(thread, None, 1).await?.epoch == epoch,
                    "原生历史内容已变化"
                );
            }
            replace_text(&mut input, replacement)?;
            ensure!(
                turns::edit_head(&self.client, thread, point.turn()).await? == head
                    && self.pending_approvals().is_empty()
                    && authorized(),
                "原生历史或权限已变化"
            );
            Ok((head.previous, model, input))
        };
        let (previous, model, input) = tokio::time::timeout(WRITE, prepare)
            .await
            .map_err(|e| DispatchFailure::NotSent(e.into()))?
            .map_err(DispatchFailure::NotSent)?;
        let dispatch = async {
            let result = self
                .client
                .request(
                    expected.proxy_generation,
                    "thread/revert",
                    json!({"threadId":thread,"beforeTurnId":point.turn()}),
                    WRITE,
                    None,
                )
                .await?;
            let updated = &result["thread"];
            validate_thread_identity(&expected.thread, updated)?;
            check_snapshot(updated, &model)?;
            check().await?;
            check_snapshot(&self.read_thread().await?, &model)?;
            let latest = turns::latest(&self.client, thread, READ).await?;
            ensure!(
                latest[0]["id"].as_str() == previous.as_deref()
                    && latest[0]["status"] != "inProgress"
                    && self.pending_approvals().is_empty()
                    && authorized(),
                "截断位置或权限未确认"
            );
            let params = json!({"threadId":thread,"clientUserMessageId":id,"input":input,"turnTrigger":"edit_user_message"});
            let result = self
                .client
                .request(expected.proxy_generation, "turn/start", params, WRITE, None)
                .await?;
            ensure!(
                matches!(
                    TurnInput::Continue(point.turn().to_owned()).delivery(&result),
                    Delivery::Accepted
                ) && result["turn"]["id"].as_str() != previous.as_deref(),
                "替换消息未确认"
            );
            Ok(())
        };
        dispatch.await.map_err(DispatchFailure::Unknown)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn edit_preserves_verified_file_context_and_images_but_not_old_text_ranges() -> Result<()> {
        let prefix = "\n# Files mentioned by the user:\r\n## a: /work/a\r\n## My request:\r\n";
        let text = format!("{prefix}原问题");
        let hash = Sha256::digest(text.as_bytes()).into();
        let image = json!({"type":"image","url":"data:image/png;base64,AAAA","detail":null});
        let mut input = json!([image,{"type":"text","text":text,"text_elements":[{"start":2}]}]);
        check_input(&input, hash)?;
        replace_text(&mut input, "新问题")?;
        assert_eq!(
            input,
            json!([image,{"type":"text","text":format!("{prefix}新问题"),"text_elements":[]}])
        );
        assert!(check_input(&input, hash).is_err());
        assert!(
            check_input(
                &json!([{"type":"text","text":text},{"type":"text","text":text}]),
                hash
            )
            .is_err()
        );
        assert!(
            check_input(
                &json!([{"type":"text","text":text},{"type":"unknown"}]),
                hash
            )
            .is_err()
        );
        Ok(())
    }
}
