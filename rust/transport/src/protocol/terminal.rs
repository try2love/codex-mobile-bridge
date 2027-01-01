//! Dedicated terminal stdio mode. Partial I/O retires the channel.
use super::{Query, REQUEST_LIMIT, RESPONSE_LIMIT, hello, receive, send};
use anyhow::{Context, Result, ensure};
use bridge_app::RemoteTerminal;
use bridge_domain::terminal::{Action, Reply};
use serde::{Deserialize, Serialize};
use std::time::Duration;
use tokio::{
    io::{AsyncRead, AsyncWrite},
    process::Child,
    time::timeout,
};
use uuid::Uuid;

const INPUT_LIMIT: u32 = 128 * 1024;
const OUTPUT_LIMIT: u32 = 2 * 1024 * 1024;

#[derive(Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
struct Request {
    thread: Uuid,
    action: Action,
}
#[derive(Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
struct Response {
    thread: Uuid,
    reply: Reply,
}

pub struct TerminalChannel {
    child: Option<Child>,
    thread: Uuid,
}
impl TerminalChannel {
    pub(crate) fn new(child: Child, thread: Uuid) -> Self {
        Self {
            child: Some(child),
            thread,
        }
    }
}

#[async_trait::async_trait]
impl RemoteTerminal for TerminalChannel {
    async fn request(&mut self, action: Action) -> Result<Reply> {
        ensure!(action.valid(), "invalid terminal operation");
        let mut child = self
            .child
            .take()
            .context("终端连接已中断；请核对执行结果，不会自动重连")?;
        let id = Uuid::new_v4();
        let frame = timeout(Duration::from_secs(12), async {
            send(
                child.stdin.as_mut().context("missing input")?,
                id,
                Request {
                    thread: self.thread,
                    action,
                },
                INPUT_LIMIT,
            )
            .await?;
            receive::<Response>(
                child.stdout.as_mut().context("missing output")?,
                OUTPUT_LIMIT,
            )
            .await?
            .context("terminal helper closed")
        })
        .await??;
        ensure!(
            frame.id == id && frame.body.thread == self.thread,
            "wrong terminal reply"
        );
        self.child = Some(child);
        Ok(frame.body.reply)
    }

    async fn close(&mut self) -> Result<()> {
        if let Some(mut child) = self.child.take() {
            drop(child.stdin.take());
            ensure!(
                timeout(Duration::from_secs(5), child.wait())
                    .await??
                    .success(),
                "terminal helper failed"
            );
        }
        Ok(())
    }
}

pub async fn serve_terminal(
    mut input: impl AsyncRead + Unpin,
    mut output: impl AsyncWrite + Unpin,
    mut handle: impl AsyncFnMut(Uuid, Action) -> Result<Reply>,
) -> Result<()> {
    let first = receive::<Query>(&mut input, REQUEST_LIMIT)
        .await?
        .context("missing hello")?;
    ensure!(matches!(first.body, Query::Hello), "expected hello");
    send(&mut output, first.id, hello(), RESPONSE_LIMIT).await?;
    let mut bound = None;
    while let Some(frame) = timeout(
        Duration::from_secs(10),
        receive::<Request>(&mut input, INPUT_LIMIT),
    )
    .await??
    {
        let Request { thread, action } = frame.body;
        ensure!(
            !thread.is_nil() && action.valid(),
            "invalid terminal request"
        );
        ensure!(
            *bound.get_or_insert(thread) == thread,
            "terminal thread changed"
        );
        let reply = handle(thread, action).await?;
        send(
            &mut output,
            frame.id,
            Response { thread, reply },
            OUTPUT_LIMIT,
        )
        .await?;
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use bridge_domain::terminal::Directory;
    use std::sync::{
        Arc,
        atomic::{AtomicUsize, Ordering},
    };
    use tokio::io::{AsyncWriteExt, duplex, split};

    #[tokio::test]
    async fn terminal_protocol_binds_one_thread_and_preserves_request_ids() {
        let (client, server) = duplex(4096);
        let (input, output) = split(server);
        let calls = Arc::new(AtomicUsize::new(0));
        let observed = calls.clone();
        let serving = tokio::spawn(async move {
            serve_terminal(input, output, async move |_, _| {
                observed.fetch_add(1, Ordering::AcqRel);
                Ok(Reply::Accepted)
            })
            .await
        });
        let (mut input, mut output) = split(client);
        super::super::exchange(&mut input, &mut output, Query::Hello)
            .await
            .unwrap();
        let thread = Uuid::new_v4();
        let id = Uuid::new_v4();
        send(
            &mut output,
            id,
            Request {
                thread,
                action: Action::Inspect {
                    directory: Directory::Project,
                },
            },
            INPUT_LIMIT,
        )
        .await
        .unwrap();
        let frame = receive::<Response>(&mut input, OUTPUT_LIMIT)
            .await
            .unwrap()
            .unwrap();
        assert_eq!(frame.id, id);
        assert_eq!(frame.body.thread, thread);
        assert!(matches!(frame.body.reply, Reply::Accepted));
        send(
            &mut output,
            Uuid::new_v4(),
            Request {
                thread: Uuid::new_v4(),
                action: Action::Inspect {
                    directory: Directory::Project,
                },
            },
            INPUT_LIMIT,
        )
        .await
        .unwrap();
        assert!(serving.await.unwrap().is_err());
        assert_eq!(calls.load(Ordering::Acquire), 1);
    }

    #[tokio::test]
    async fn terminal_protocol_rejects_other_revisions_before_dispatch() {
        for version in [super::super::VERSION - 1, super::super::VERSION + 1] {
            let (mut client, server) = duplex(4096);
            let (input, output) = split(server);
            let serving = tokio::spawn(serve_terminal(input, output, async |_, _| {
                panic!("incompatible hello reached terminal handler");
            }));
            let bytes = serde_json::to_vec(&serde_json::json!({
                "version":version, "id":Uuid::new_v4(), "body":{"method":"hello"}
            }))
            .unwrap();
            client.write_u32(bytes.len() as u32).await.unwrap();
            client.write_all(&bytes).await.unwrap();
            assert!(serving.await.unwrap().is_err());
        }
    }

    #[tokio::test]
    async fn terminal_protocol_rejects_history_unknown_fields_and_oversized_frames() {
        let thread = Uuid::new_v4();
        for body in [
            serde_json::json!({"method":"history","params":{"thread":thread,"limit":10}}),
            serde_json::json!({"thread":thread,"action":{"action":"inspect","directory":"project"},"cwd":"/injected"}),
            serde_json::json!({"thread":thread,"action":{"action":"input","inputId":Uuid::nil(),"data":"x"}}),
            serde_json::json!({"thread":thread,"action":{"action":"stopCommand","after":1_000_000_000_001_u64}}),
            serde_json::Value::Null,
        ] {
            let (client, server) = duplex(4096);
            let (input, output) = split(server);
            let serving = tokio::spawn(serve_terminal(input, output, async |_, _| {
                panic!("invalid request reached terminal handler");
            }));
            let (mut input, mut output) = split(client);
            super::super::exchange(&mut input, &mut output, Query::Hello)
                .await
                .unwrap();
            if body.is_null() {
                output.write_u32(INPUT_LIMIT + 1).await.unwrap();
            } else {
                let bytes = serde_json::to_vec(&serde_json::json!({
                    "version":super::super::VERSION,"id":Uuid::new_v4(),"body":body
                }))
                .unwrap();
                output.write_u32(bytes.len() as u32).await.unwrap();
                output.write_all(&bytes).await.unwrap();
            }
            assert!(serving.await.unwrap().is_err());
        }
    }
}
