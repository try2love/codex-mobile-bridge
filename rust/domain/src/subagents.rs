//! Descendants have saved messages only. They never carry a session owner,
//! file handles, image references or action capabilities.
use crate::HistoryRole;
use serde::{Deserialize, Serialize};
use std::collections::HashSet;
use uuid::Uuid;

pub const MAX_AGENTS: usize = 128;
pub const MAX_TURNS: usize = 10;

#[derive(Debug, Deserialize, Serialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct Agent {
    pub id: Uuid,
    pub parent_id: Uuid,
    pub title: String,
    pub nickname: Option<String>,
    pub role: Option<String>,
    pub path: Option<String>,
    pub updated: i64,
    pub archived: bool,
}

#[derive(Clone, Copy, Debug, Deserialize, Serialize)]
#[serde(rename_all = "camelCase")]
pub enum Status {
    InProgress,
    Completed,
    Interrupted,
}

#[derive(Debug, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub struct SavedMessage {
    pub id: String,
    pub kind: String,
    pub role: HistoryRole,
    pub text: String,
    pub timestamp: Option<String>,
}

#[derive(Debug, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub struct SavedTurn {
    pub id: String,
    pub status: Option<Status>,
    pub messages: Vec<SavedMessage>,
}

#[derive(Debug, Deserialize, Serialize)]
#[serde(untagged, rename_all_fields = "camelCase", deny_unknown_fields)]
pub enum Subagents {
    Tree {
        thread: Uuid,
        agents: Vec<Agent>,
        limited: bool,
    },
    Detail {
        thread: Uuid,
        id: Uuid,
        title: String,
        turns: Vec<SavedTurn>,
        history_complete: bool,
        saved: bool,
    },
}

impl Subagents {
    pub fn matches(&self, root: Uuid, selected: Option<Uuid>) -> bool {
        if root.is_nil() {
            return false;
        }
        match self {
            Self::Tree { thread, agents, .. } => {
                let mut seen = HashSet::from([root]);
                *thread == root
                    && selected.is_none()
                    && agents.len() <= MAX_AGENTS
                    && agents.iter().all(|agent| {
                        !agent.id.is_nil()
                            && seen.contains(&agent.parent_id)
                            && seen.insert(agent.id)
                    })
            }
            Self::Detail {
                thread,
                id,
                saved,
                turns,
                ..
            } => {
                *thread == root
                    && Some(*id) == selected
                    && !id.is_nil()
                    && *id != root
                    && *saved
                    && turns.len() <= MAX_TURNS
            }
        }
    }
}
