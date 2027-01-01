//! Dedicated stdio mode. No control commands are registered on history or Codex transports.
use super::{Query, REQUEST_LIMIT, RESPONSE_LIMIT, hello, receive, send};
use anyhow::{Context, Result, ensure};
use serde::{Deserialize, Serialize, de::DeserializeOwned};
use std::time::Duration;
use tokio::{
    io::{AsyncRead, AsyncWrite},
    process::Child,
    time::timeout,
};
use uuid::Uuid;

const CONTROL_LIMIT: u32 = 160 * 1024;
const REPLY_LIMIT: u32 = 2 * 1024 * 1024;

#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct Request<C> {
    target: String,
    session: String,
    command: C,
}

#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct Response<R> {
    session: String,
    reply: R,
}

pub struct ClaudeChannel {
    child: Option<Child>,
    target: String,
    session: String,
}

impl ClaudeChannel {
    pub(crate) fn new(child: Child, target: String, session: String) -> Self {
        Self {
            child: Some(child),
            target,
            session,
        }
    }

    pub async fn request<R: DeserializeOwned>(&mut self, command: &impl Serialize) -> Result<R> {
        // Cancellation or a partial frame retires the channel. Never feed a late
        // reply into the next command or silently reconnect a writer.
        let mut child = self.child.take().context("Claude helper disconnected")?;
        let id = Uuid::new_v4();
        let request = Request {
            target: self.target.clone(),
            session: self.session.clone(),
            command,
        };
        let frame = timeout(Duration::from_secs(45), async {
            send(
                child.stdin.as_mut().context("missing input")?,
                id,
                request,
                CONTROL_LIMIT,
            )
            .await?;
            receive::<Response<R>>(
                child.stdout.as_mut().context("missing output")?,
                REPLY_LIMIT,
            )
            .await?
            .context("Claude helper closed")
        })
        .await??;
        ensure!(
            frame.id == id && frame.body.session == self.session,
            "wrong Claude reply"
        );
        self.child = Some(child);
        Ok(frame.body.reply)
    }

    pub async fn close(mut self) -> Result<()> {
        if let Some(mut child) = self.child.take() {
            drop(child.stdin.take());
            ensure!(
                timeout(Duration::from_secs(10), child.wait())
                    .await??
                    .success(),
                "Claude helper failed"
            );
        }
        Ok(())
    }
}

pub async fn serve_claude_control<C: DeserializeOwned, R: Serialize>(
    mut input: impl AsyncRead + Unpin,
    mut output: impl AsyncWrite + Unpin,
    mut handle: impl AsyncFnMut(String, String, C) -> Result<R>,
) -> Result<()> {
    let first = receive::<Query>(&mut input, REQUEST_LIMIT)
        .await?
        .context("missing hello")?;
    ensure!(matches!(first.body, Query::Hello), "expected hello");
    send(&mut output, first.id, hello(), RESPONSE_LIMIT).await?;
    let mut bound = None;
    while let Some(frame) = receive::<Request<C>>(&mut input, CONTROL_LIMIT).await? {
        let Request {
            target,
            session,
            command,
        } = frame.body;
        crate::claude::claude_session_id(&target, &session)?;
        let original = bound.get_or_insert_with(|| session.clone());
        ensure!(original == &session, "Claude session changed");
        let reply = handle(target, session.clone(), command).await?;
        send(
            &mut output,
            frame.id,
            Response { session, reply },
            REPLY_LIMIT,
        )
        .await?;
    }
    Ok(())
}
