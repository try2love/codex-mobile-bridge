use super::Index;
use anyhow::{Context, Result, ensure};
use bridge_domain::subagents::{Agent, MAX_AGENTS, Subagents};
use rusqlite::params;
use std::collections::HashSet;
use std::path::PathBuf;
use uuid::Uuid;

const MAX_DEPTH: usize = 32;
// A UUID occurring elsewhere in source (e.g. a guardian) is not a spawn edge.
// Ordinary CLI sources are plain strings, so guard JSON extraction explicitly.
const PARENT: &str = "CASE WHEN json_valid(source) THEN json_extract(source, '$.subagent.thread_spawn.parent_thread_id') END";

impl Index {
    pub(super) fn subagents(&self, thread: Uuid, agent: Option<Uuid>) -> Result<Subagents> {
        ensure!(!thread.is_nil(), "invalid root");
        let snapshot = self.db.unchecked_transaction()?;
        // Ordinary history access is the only authority for a root. Descendants
        // stay excluded from Index::thread, including for nested requests.
        self.thread(thread)?;
        let result = match agent {
            None => self.agent_tree(thread)?,
            Some(id) => {
                let (title, path) = self.agent_record(thread, id)?;
                let (turns, history_complete) =
                    crate::history::subagent_turns(&self.root, id, path)?;
                Subagents::Detail {
                    thread,
                    id,
                    title,
                    turns,
                    history_complete,
                    saved: true,
                }
            }
        };
        snapshot.commit()?;
        ensure!(result.matches(thread, agent), "invalid subagent tree");
        Ok(result)
    }

    fn agent_tree(&self, thread: Uuid) -> Result<Subagents> {
        let label = |column: &str| {
            let fallback = format!("json_extract(t.source, '$.subagent.thread_spawn.{column}')");
            if self.columns.contains(column) {
                format!("coalesce(nullif(t.{column}, ''), {fallback})")
            } else {
                fallback
            }
        };
        // Build the edge index once, not one full scan for every descendant.
        // Bound the recursive work itself, before joining titles and labels.
        let sql = format!(
            "WITH RECURSIVE edges AS MATERIALIZED (
                SELECT id, {PARENT} AS parent, updated_at FROM threads
                WHERE instr(source, '\"subagent\"') > 0
             ), tree(id, parent, depth, updated) AS (
                SELECT id, parent, 1, updated_at FROM edges WHERE parent = ?1
                UNION ALL
                SELECT e.id, e.parent, tree.depth + 1, e.updated_at
                FROM tree JOIN edges e ON e.parent = tree.id WHERE tree.depth < ?2
                ORDER BY 3, 4 DESC, 1 LIMIT ?3
             )
             SELECT t.id, tree.parent, {}, {}, {}, {}, t.updated_at, t.archived
             FROM tree JOIN threads t ON t.id = tree.id
             ORDER BY tree.depth, tree.updated DESC, t.id",
            self.agent_title(),
            label("agent_nickname"),
            label("agent_role"),
            label("agent_path")
        );
        let mut query = self.db.prepare(&sql)?;
        let mut rows = query.query(params![
            thread.to_string(),
            MAX_DEPTH as i64,
            MAX_AGENTS as i64
        ])?;
        let mut agents = Vec::new();
        while let Some(row) = rows.next()? {
            agents.push(Agent {
                id: row.get::<_, String>(0)?.parse()?,
                parent_id: row.get::<_, String>(1)?.parse()?,
                title: row.get(2)?,
                nickname: row.get(3)?,
                role: row.get(4)?,
                path: row.get(5)?,
                updated: row.get(6)?,
                archived: row.get(7)?,
            });
        }
        Ok(Subagents::Tree {
            thread,
            limited: agents.len() == MAX_AGENTS,
            agents,
        })
    }

    fn agent_title(&self) -> &'static str {
        if self.columns.contains("name") {
            "coalesce(nullif(t.name, ''), nullif(t.title, ''), '子智能体')"
        } else {
            "coalesce(nullif(t.title, ''), '子智能体')"
        }
    }

    fn agent_record(&self, thread: Uuid, id: Uuid) -> Result<(String, PathBuf)> {
        let mut query = self.db.prepare(&format!(
            "SELECT {PARENT}, {}, rollout_path FROM threads t WHERE id = ?1 AND instr(source, '\"subagent\"') > 0",
            self.agent_title()
        ))?;
        let mut current = id;
        let mut seen = HashSet::new();
        let mut record = None;
        while current != thread {
            ensure!(
                !current.is_nil() && seen.len() < MAX_DEPTH && seen.insert(current),
                "invalid subagent ancestry"
            );
            let mut rows = query.query([current.to_string()])?;
            let row = rows.next()?.context("subagent missing")?;
            if current == id {
                record = Some((row.get(1)?, PathBuf::from(row.get::<_, String>(2)?)));
            }
            current = row.get::<_, String>(0)?.parse()?;
            ensure!(rows.next()?.is_none(), "ambiguous subagent");
        }
        record.context("expected a descendant")
    }
}

#[cfg(test)]
mod tests;
