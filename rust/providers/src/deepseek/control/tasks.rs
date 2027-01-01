//! The plugin enumerates only this session's jobs and children. Native ids
//! stay here. Stop re-reads the list and the plugin checks ownership again.
use super::{CHANGED, Command, ControlState, INVALID, Reader, Verified};
use anyhow::{Context, Result, ensure};
use serde::Deserialize;
use serde_json::{Value, json};
use std::collections::HashSet;
use uuid::Uuid;

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct TaskList {
    tasks: Vec<Task>,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Task {
    id: String,
    title: String,
    kind: Option<String>,
    status: String,
    cancellable: bool,
}

impl Task {
    fn can_stop(&self) -> bool {
        self.status == "running" && self.cancellable
    }
}

impl TaskList {
    fn scoped(self, session: Uuid) -> Result<Vec<(Uuid, Task)>> {
        ensure!(self.tasks.len() <= 1024, INVALID);
        let mut ids = HashSet::new();
        let mut rows = Vec::with_capacity(self.tasks.len());
        for task in self.tasks {
            let (kind, native) = task.id.split_once(':').context(INVALID)?;
            ensure!(
                (kind == "job" || (kind == "child" && task.kind.as_deref() == Some("subagent")))
                    && !native.trim().is_empty()
                    && native.len() <= 512
                    && !native.chars().any(char::is_control)
                    && task.title.len() <= 4096
                    && !task.title.contains('\0')
                    && task.status.len() <= 64
                    && !task.status.chars().any(char::is_control),
                INVALID
            );
            let id = Uuid::new_v5(&session, task.id.as_bytes());
            ensure!(ids.insert(id), INVALID);
            rows.push((id, task));
        }
        Ok(rows)
    }
}

impl ControlState {
    pub(super) fn supports_tasks(&self) -> bool {
        self.ready && self.capabilities["tasks"] == true
    }

    async fn scoped_tasks(&self, reader: &Reader<'_>) -> Result<Vec<(Uuid, Task)>> {
        ensure!(self.supports_tasks(), CHANGED);
        reader
            .tasks(&self.sid)
            .await?
            .scoped(Uuid::parse_str(&self.public_id)?)
    }

    pub async fn tasks(&self, plugin: &Verified) -> Result<Value> {
        let reader = plugin.connect().await?;
        let rows = self.scoped_tasks(&reader).await?;
        ensure!(
            plugin.observe(&reader, &self.public_id).await?.version == self.version,
            CHANGED
        );
        let tasks: Vec<_> = rows.into_iter().map(|(id, task)| {
            let kind = if task.id.starts_with("job:") { "job" } else { "subagent" };
            json!({"id":id,"kind":kind,"title":task.title,"status":task.status,"cancellable":task.can_stop()})
        }).collect();
        Ok(json!({"tasks":tasks}))
    }

    pub(super) async fn stop_task(&self, reader: &Reader<'_>, task_id: Uuid) -> Result<Command> {
        let (_, task) = self
            .scoped_tasks(reader)
            .await?
            .into_iter()
            .find(|(id, item)| *id == task_id && item.can_stop())
            .context(CHANGED)?;
        Ok(Command {
            action: "stop-task",
            body: json!({"taskId":task.id}),
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn task_keys_include_parent_and_kind_and_reject_duplicate_targets() -> Result<()> {
        let job = json!({"id":"job:1","kind":"bash","title":"Build","status":"running","cancellable":true});
        let child = json!({"id":"child:1","kind":"subagent","title":"Review","status":"idle","cancellable":true});
        let read = |rows: Value| serde_json::from_value::<TaskList>(json!({"tasks":rows}));
        let session = Uuid::new_v4();
        let tasks = read(json!([job, child]))?.scoped(session)?;
        assert!(tasks[0].1.can_stop() && !tasks[1].1.can_stop());
        assert_ne!(tasks[0].0, tasks[1].0);
        assert_ne!(tasks[0].0, read(json!([job]))?.scoped(Uuid::new_v4())?[0].0);
        assert!(read(json!([job, job]))?.scoped(session).is_err());
        let mut forged = job;
        forged["id"] = json!("child:fake");
        assert!(read(json!([forged]))?.scoped(session).is_err());
        Ok(())
    }
}
