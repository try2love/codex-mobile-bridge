//! The foreground CLI alone can authorize a Web process. HTTP callers can
//! inspect availability and use the mounted UI, never start or select a target.
mod proxy;

use crate::server::Gateway;
use anyhow::{Result, ensure};
use axum::{
    Json, Router,
    extract::State,
    routing::{any, get},
};
use bridge_platform::{HarnessProgram, HarnessWebProcess};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use std::{
    path::PathBuf,
    process::ChildStdout,
    sync::{Arc, Mutex},
    time::{Duration, Instant},
};
use tokio_util::sync::CancellationToken;
use uuid::Uuid;

const CHANGED: &str = "Harness 状态已变化，请重新核对";

#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub enum Command {
    Review { workspace: PathBuf },
    Start { ticket: Uuid },
    Status,
    Stop { owner: Uuid },
}

struct Review {
    id: Uuid,
    expires: Instant,
    program: HarnessProgram,
    workspace: PathBuf,
    home: PathBuf,
}

impl Review {
    fn summary(&self, state: &str) -> Value {
        json!({"state":state,"id":self.id,"executable":self.program.entry(),
            "runtime":self.program.host(),"workspace":self.workspace,"home":self.home})
    }
}

type Process = Arc<Mutex<Option<HarnessWebProcess>>>;

struct Instance {
    review: Review,
    process: Process,
    cancel: CancellationToken,
    endpoint: Option<Arc<proxy::Endpoint>>,
}

impl Drop for Instance {
    fn drop(&mut self) {
        self.cancel.cancel();
        self.process.lock().unwrap().take();
    }
}

#[derive(Default)]
enum Phase {
    #[default]
    Stopped,
    Reviewed(Review),
    Active(Instance),
    Failed,
}

impl Phase {
    fn name(&self) -> &'static str {
        match self {
            Self::Active(owner)
                if owner
                    .process
                    .lock()
                    .unwrap()
                    .as_ref()
                    .is_none_or(|child| child.exited().unwrap_or(true)) =>
            {
                "failed"
            }
            Self::Active(owner) if owner.endpoint.is_some() => "running",
            Self::Active(_) => "starting",
            Self::Failed => "failed",
            _ => "stopped",
        }
    }
}

#[derive(Default)]
pub(crate) struct Panel(Mutex<Phase>);

impl Panel {
    pub(crate) fn control(self: &Arc<Self>, service: &Gateway, command: Command) -> Result<Value> {
        ensure!(
            !service.shutdown.is_cancelled() && service.local_management,
            CHANGED
        );
        let mut phase = self.0.lock().unwrap();
        match command {
            Command::Review { workspace } => {
                if let Phase::Active(active) = &*phase {
                    return Ok(active.review.summary(phase.name()));
                }
                let home = service.directory.root().join("harness-home");
                let program = HarnessProgram::inspect(&workspace, &home)?;
                let review = Review {
                    id: Uuid::new_v4(),
                    expires: Instant::now() + Duration::from_secs(300),
                    program,
                    workspace,
                    home,
                };
                let summary = review.summary("stopped");
                *phase = Phase::Reviewed(review);
                return Ok(summary);
            }
            Command::Start { ticket } => {
                ensure!(
                    matches!(&*phase, Phase::Reviewed(review) if review.id==ticket && review.expires>Instant::now()),
                    CHANGED
                );
                let Phase::Reviewed(mut review) = std::mem::take(&mut *phase) else {
                    unreachable!()
                };
                let (process, output) = review.program.launch()?;
                // A consumed launch ticket must not double as a stop grant.
                review.id = Uuid::new_v4();
                let id = review.id;
                let cancel = service.shutdown.child_token();
                let process = Arc::new(Mutex::new(Some(process)));
                *phase = Phase::Active(Instance {
                    review,
                    process: process.clone(),
                    cancel: cancel.clone(),
                    endpoint: None,
                });
                let panel = self.clone();
                tokio::spawn(async move {
                    let _ = cancel
                        .run_until_cancelled(panel.watch(id, process, output, &cancel))
                        .await;
                    let mut state = panel.0.lock().unwrap();
                    if matches!(&*state,Phase::Active(current) if current.review.id==id) {
                        *state = Phase::Failed;
                    }
                });
                return Ok(json!({"state":"starting","id":id}));
            }
            Command::Status => {
                if let Phase::Active(active) = &*phase {
                    return Ok(json!({"state":phase.name(),"id":active.review.id}));
                }
            }
            Command::Stop { owner } => {
                ensure!(
                    matches!(&*phase,Phase::Active(active) if active.review.id==owner),
                    CHANGED
                );
                *phase = Phase::Stopped;
            }
        }
        Ok(json!({"state":phase.name()}))
    }

    async fn watch(
        &self,
        id: Uuid,
        process: Process,
        output: ChildStdout,
        cancel: &CancellationToken,
    ) -> Result<()> {
        let (port, token) = bridge_providers::deepseek::web::announced(output).await?;
        let endpoint =
            Arc::new(proxy::Endpoint::open(&process, port, token, cancel.clone()).await?);
        {
            let mut state = self.0.lock().unwrap();
            let Phase::Active(active) = &mut *state else {
                return Ok(());
            };
            ensure!(active.review.id == id, CHANGED);
            active.endpoint = Some(endpoint);
        }
        while !process
            .lock()
            .unwrap()
            .as_ref()
            .is_none_or(|child| child.exited().unwrap_or(true))
        {
            tokio::time::sleep(Duration::from_millis(350)).await;
        }
        Ok(())
    }

    pub(crate) fn stop(&self) {
        *self.0.lock().unwrap() = Phase::Stopped;
    }

    fn endpoint(&self) -> Option<Arc<proxy::Endpoint>> {
        let state = self.0.lock().unwrap();
        let Phase::Active(active) = &*state else {
            return None;
        };
        if active.cancel.is_cancelled() || state.name() != "running" {
            return None;
        }
        active.endpoint.clone()
    }

    pub(crate) fn running(&self) -> bool {
        self.endpoint().is_some()
    }
}

async fn status(State(service): State<Arc<Gateway>>) -> Json<Value> {
    let state = service.harness.0.lock().unwrap();
    let name = state.name();
    Json(json!({"state":name,"running":name=="running","url":"/harness/","console":"linux"}))
}

pub(crate) fn routes(routes: Router<Arc<Gateway>>) -> Router<Arc<Gateway>> {
    routes
        .route("/api/harness", get(status))
        .route(
            "/harness",
            get(|| async { axum::response::Redirect::to("/harness/") }),
        )
        .route("/harness/", any(proxy::serve))
        .route("/harness/{*path}", any(proxy::serve))
}
