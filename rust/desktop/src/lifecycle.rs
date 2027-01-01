use anyhow::{Result, bail, ensure};
use std::future::Future;
use tokio::sync::watch;

#[derive(Clone)]
pub struct CommandLifecycle {
    updates: watch::Sender<LifecycleState>,
}

#[derive(Clone, Copy)]
struct LifecycleState {
    closing: bool,
    active: usize,
}

struct ActiveCommand {
    updates: watch::Sender<LifecycleState>,
}

impl Default for CommandLifecycle {
    fn default() -> Self {
        let (updates, _) = watch::channel(LifecycleState {
            closing: false,
            active: 0,
        });
        Self { updates }
    }
}

impl CommandLifecycle {
    pub fn is_closing(&self) -> bool {
        self.updates.borrow().closing
    }

    pub fn run<Operation, Output>(
        &self,
        operation: Operation,
    ) -> impl Future<Output = Result<Output>> + use<Operation, Output>
    where
        Operation: Future<Output = Result<Output>>,
    {
        let registration = self.register();
        let mut updates = self.updates.subscribe();
        async move {
            let _active_command = registration?;
            tokio::select! {
                biased;
                _ = updates.wait_for(|state| state.closing) => {
                    bail!("桌面程序正在退出，操作已取消")
                }
                result = operation => result,
            }
        }
    }

    pub async fn close(&self) {
        let mut updates = self.updates.subscribe();
        self.updates.send_if_modified(|state| {
            if state.closing {
                return false;
            }
            state.closing = true;
            true
        });
        let _ = updates.wait_for(|state| state.active == 0).await;
    }

    fn register(&self) -> Result<ActiveCommand> {
        let mut accepted = false;
        self.updates.send_if_modified(|state| {
            if state.closing {
                return false;
            }
            state.active += 1;
            accepted = true;
            true
        });
        ensure!(accepted, "桌面程序正在退出，不能接收新操作");
        Ok(ActiveCommand {
            updates: self.updates.clone(),
        })
    }
}

impl Drop for ActiveCommand {
    fn drop(&mut self) {
        self.updates.send_modify(|state| state.active -= 1);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::{
        future::{pending, poll_fn},
        sync::{
            Arc,
            atomic::{AtomicBool, Ordering},
        },
        task::Poll,
        time::Duration,
    };
    use tokio::{sync::Barrier, time::timeout};

    const DEADLINE: Duration = Duration::from_secs(5);

    #[tokio::test]
    async fn completed_actions_preserve_their_result_and_release_registration() -> Result<()> {
        let lifecycle = CommandLifecycle::default();
        assert_eq!(lifecycle.run(async { Ok(42) }).await?, 42);
        let error = lifecycle
            .run(std::future::ready(Err::<(), _>(anyhow::anyhow!(
                "fixture failure"
            ))))
            .await
            .expect_err("action errors must pass through");
        assert_eq!(error.to_string(), "fixture failure");
        assert_eq!(lifecycle.updates.borrow().active, 0);
        timeout(DEADLINE, lifecycle.close()).await?;
        Ok(())
    }

    #[tokio::test]
    async fn closing_cancels_pending_actions_and_rejects_new_actions_without_polling() -> Result<()>
    {
        let lifecycle = CommandLifecycle::default();
        let action = tokio::spawn(lifecycle.run(pending::<Result<()>>()));
        timeout(DEADLINE, lifecycle.close()).await?;
        let result = timeout(DEADLINE, action).await??;
        assert!(
            result
                .expect_err("pending action must cancel")
                .to_string()
                .contains("退出")
        );

        let polled = Arc::new(AtomicBool::new(false));
        let action_polled = polled.clone();
        let rejected = lifecycle
            .run(async move {
                action_polled.store(true, Ordering::SeqCst);
                Ok(())
            })
            .await;
        assert!(rejected.is_err());
        assert!(!polled.load(Ordering::SeqCst));
        assert_eq!(lifecycle.updates.borrow().active, 0);
        Ok(())
    }

    #[tokio::test]
    async fn registration_is_synchronous_and_dropping_an_unpolled_action_releases_close()
    -> Result<()> {
        let lifecycle = CommandLifecycle::default();
        let action = lifecycle.run(pending::<Result<()>>());
        assert_eq!(lifecycle.updates.borrow().active, 1);
        let mut closing = Box::pin(lifecycle.close());
        poll_fn(|context| {
            assert!(closing.as_mut().poll(context).is_pending());
            Poll::Ready(())
        })
        .await;
        drop(action);
        timeout(DEADLINE, closing).await?;
        assert_eq!(lifecycle.updates.borrow().active, 0);
        Ok(())
    }

    #[tokio::test]
    async fn repeated_close_is_safe() -> Result<()> {
        let lifecycle = CommandLifecycle::default();
        for _ in 0..8 {
            timeout(DEADLINE, lifecycle.close()).await?;
            assert!(lifecycle.run(async { Ok(()) }).await.is_err());
        }
        Ok(())
    }

    #[tokio::test]
    async fn multiple_close_waiters_are_not_lost_when_the_last_action_releases() -> Result<()> {
        let lifecycle = CommandLifecycle::default();
        let action = lifecycle.run(pending::<Result<()>>());
        let mut waiters = (0..8)
            .map(|_| Box::pin(lifecycle.close()))
            .collect::<Vec<_>>();
        for waiter in &mut waiters {
            poll_fn(|context| {
                assert!(waiter.as_mut().poll(context).is_pending());
                Poll::Ready(())
            })
            .await;
        }
        drop(action);
        timeout(DEADLINE, async {
            for waiter in waiters {
                waiter.await;
            }
        })
        .await?;
        Ok(())
    }

    #[tokio::test(flavor = "multi_thread", worker_threads = 4)]
    async fn action_registration_racing_with_close_never_escapes_the_drain() -> Result<()> {
        for _ in 0..32 {
            let lifecycle = CommandLifecycle::default();
            let closed = Arc::new(AtomicBool::new(false));
            let start = Arc::new(Barrier::new(9));
            let mut actions = Vec::new();
            for _ in 0..8 {
                let action_lifecycle = lifecycle.clone();
                let action_closed = closed.clone();
                let action_start = start.clone();
                actions.push(tokio::spawn(async move {
                    action_start.wait().await;
                    action_lifecycle
                        .run(async move {
                            assert!(!action_closed.load(Ordering::SeqCst));
                            tokio::task::yield_now().await;
                            assert!(!action_closed.load(Ordering::SeqCst));
                            Ok(())
                        })
                        .await
                }));
            }
            start.wait().await;
            timeout(DEADLINE, lifecycle.close()).await?;
            closed.store(true, Ordering::SeqCst);
            for action in actions {
                let _ = timeout(DEADLINE, action).await??;
            }
            assert_eq!(lifecycle.updates.borrow().active, 0);
            assert!(lifecycle.run(async { Ok(()) }).await.is_err());
        }
        Ok(())
    }
}
