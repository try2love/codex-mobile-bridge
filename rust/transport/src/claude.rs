//! The history reader has no session writer, account operation or Codex home.
use crate::{Query, Remote, Response};
use anyhow::{Result, bail, ensure};
use bridge_domain::claude::{ClaudeAccess, ClaudeCapabilities, ClaudeSession, ClaudeSyncRole};
pub use bridge_domain::claude::{ClaudePage, ClaudeRead, ClaudeSnapshot};
use std::collections::HashSet;

fn is_digest(value: &str) -> bool {
    value.len() == 64
        && value
            .bytes()
            .all(|b| b.is_ascii_hexdigit() && !b.is_ascii_uppercase())
}

fn valid_origin(origin: &str, target: &str) -> bool {
    origin
        .strip_prefix(&format!("remote-{target}-"))
        .is_some_and(is_digest)
}

pub fn claude_session_id(target: &str, id: &str) -> Result<uuid::Uuid> {
    ensure!(is_digest(target), "invalid Claude target");
    let (origin, raw) = id
        .strip_prefix("claude:")
        .and_then(|rest| rest.split_once(':'))
        .ok_or_else(|| anyhow::anyhow!("invalid Claude session ID"))?;
    let native = uuid::Uuid::parse_str(raw)?;
    ensure!(
        valid_origin(origin, target)
            && !native.is_nil()
            && id == format!("claude:{origin}:{native}"),
        "Claude session belongs to a different target"
    );
    Ok(native)
}

pub(crate) fn validate_request(query: &ClaudeRead, target: &str) -> Result<()> {
    ensure!(is_digest(target), "invalid Claude target");
    if let ClaudeRead::History { id, before, limit } | ClaudeRead::Sync { id, before, limit } =
        query
    {
        claude_session_id(target, id)?;
        ensure!((1..=100).contains(limit), "invalid Claude history limit");
        ensure!(
            before.as_ref().is_none_or(|value| !value.is_empty()
                && value.len() <= 4096
                && value
                    .bytes()
                    .all(|b| b.is_ascii_alphanumeric() || b == b'-' || b == b'_')),
            "invalid Claude cursor"
        );
    }
    Ok(())
}

fn valid_clock(start: Option<u64>, end: Option<u64>, completed_reply: bool) -> bool {
    match (start, end) {
        (None, None) => true,
        (Some(start), Some(end)) => {
            completed_reply
                && start > 0
                && start <= end
                && end <= bridge_domain::claude::MAX_INSTANT_MS
        }
        _ => false,
    }
}

pub fn validate_claude_snapshot(
    snapshot: &ClaudeSnapshot,
    target: &str,
    query: &ClaudeRead,
) -> Result<()> {
    ensure!(
        valid_origin(&snapshot.origin, target),
        "Claude target changed"
    );
    let check = |row: &ClaudeSession| -> Result<()> {
        ensure!(
            row.provider == "claude"
                && row.backend == "cli"
                && row.mode == "cli"
                && row.host == "local"
                && row.origin == snapshot.origin
                && !row.native_id.is_nil()
                && row.id == format!("claude:{}:{}", snapshot.origin, row.native_id)
                && row.access == ClaudeAccess::saved_cli()
                && row.capabilities == ClaudeCapabilities::default(),
            "invalid saved Claude session"
        );
        Ok(())
    };
    match (query, &snapshot.page) {
        (ClaudeRead::List {}, ClaudePage::List(list)) => {
            ensure!(list.read_only, "invalid Claude list");
            let mut seen = HashSet::new();
            for row in &list.sessions {
                check(row)?;
                ensure!(seen.insert(row.native_id), "ambiguous Claude session");
            }
        }
        (
            ClaudeRead::History { id, .. },
            ClaudePage::History {
                session,
                history,
                messages,
                ..
            },
        ) => {
            check(session)?;
            ensure!(
                session.id == *id && history.before.is_some() == history.has_more,
                "wrong Claude history page"
            );
            for message in messages {
                let timed = message.turn_started_at.is_some();
                ensure!(
                    valid_clock(
                        message.turn_started_at,
                        message.turn_completed_at,
                        message.role == "assistant"
                    ) && message.turn_completion_known == timed.then_some(true)
                        && message.phase.as_deref() == timed.then_some("final_answer")
                        && message.turn_status.as_deref() == timed.then_some("completed"),
                    "invalid Claude history clock"
                );
            }
        }
        (ClaudeRead::Sync { id, .. }, ClaudePage::Sync(page)) => {
            check(&page.session)?;
            ensure!(
                page.session.id == *id
                    && page.history.before.is_some() == page.history.has_more
                    && is_digest(&page.session_guard)
                    && page.rows.len() <= 4096,
                "wrong Claude synchronization page"
            );
            ensure!(
                page.rows.iter().all(|row| row.command.is_some()
                    == (row.role == ClaudeSyncRole::Activity)
                    && (!row.completed || row.role == ClaudeSyncRole::Assistant)
                    && valid_clock(row.turn_started_at, row.turn_completed_at, row.completed)),
                "invalid Claude synchronization row"
            );
        }
        (
            ClaudeRead::Sync {
                id,
                before: Some(_),
                ..
            },
            ClaudePage::Changed,
        ) => {
            ensure!(
                id.starts_with(&format!("claude:{}:", snapshot.origin)),
                "Claude profile changed"
            );
        }
        _ => bail!("wrong Claude reply"),
    }
    Ok(())
}

impl Remote {
    pub async fn claude_read(&self, target: String, query: ClaudeRead) -> Result<ClaudeSnapshot> {
        validate_request(&query, &target)?;
        let response = self
            .call(Query::ClaudeRead {
                target: target.clone(),
                query: query.clone(),
            })
            .await?;
        let Response::ClaudeRead(snapshot) = response else {
            bail!("Claude history unavailable");
        };
        validate_claude_snapshot(&snapshot, &target, &query)?;
        Ok(snapshot)
    }
}
