//! Harness keeps the plan flag in the agent projection and owns goal revisions.
//! A successful command reply alone does not prove either state changed.
use super::{CHANGED, ControlState, INVALID, MAX_SEQUENCE, Operation};
use anyhow::{Result, ensure};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};

#[derive(Clone, Copy, Deserialize, Serialize, PartialEq, Eq)]
#[serde(rename_all = "lowercase")]
pub enum Mode {
    Default,
    Plan,
}

#[derive(Clone, Copy, Deserialize, Serialize, PartialEq, Eq)]
#[serde(rename_all = "lowercase")]
enum Phase {
    Active,
    Paused,
    Blocked,
    Complete,
}

#[derive(Clone, Deserialize, Serialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct ExpectedGoal {
    goal_id: String,
    revision: u64,
    objective: String,
    status: Phase,
}

fn valid_objective(text: &str) -> bool {
    !text.trim().is_empty() && !text.contains('\0') && text.encode_utf16().count() <= 4000
}

impl ExpectedGoal {
    pub(super) fn read(value: &Value) -> Result<Option<Self>> {
        if value.is_null() {
            return Ok(None);
        }
        // Progress counters are display-only. They cannot identify a revision.
        let goal: Self = serde_json::from_value(json!({
            "goalId":value["goalId"], "revision":value["revision"],
            "objective":value["objective"], "status":value["status"]
        }))?;
        ensure!(
            !goal.goal_id.trim().is_empty()
                && goal.goal_id.len() <= 256
                && !goal.goal_id.chars().any(char::is_control)
                && (1..=MAX_SEQUENCE).contains(&goal.revision)
                && valid_objective(&goal.objective),
            INVALID
        );
        Ok(Some(goal))
    }

    pub(super) fn allows_send(&self) -> bool {
        matches!(self.status, Phase::Paused | Phase::Complete)
    }
}

#[derive(Clone, Serialize)]
#[serde(tag = "operation", rename_all = "lowercase")]
pub enum GoalChange {
    Set {
        objective: String,
    },
    Pause {
        expected: ExpectedGoal,
    },
    Resume {
        expected: ExpectedGoal,
    },
    Edit {
        expected: ExpectedGoal,
        objective: String,
    },
    Clear {
        expected: ExpectedGoal,
    },
}

impl ControlState {
    fn can_resume_goal(&self) -> bool {
        self.idle
            && self.capabilities["goalResume"] == true
            && self
                .goal
                .as_ref()
                .is_some_and(|goal| matches!(goal.status, Phase::Paused | Phase::Blocked))
    }

    pub fn project_modes(&self, session: &mut Value) {
        let plan = self.capabilities["plan"] == true;
        let goal = self.capabilities["goal"] == true;
        session["collaborationMode"] = json!(self.mode);
        session["access"]["canUseModes"] = json!(plan || goal);
        session["access"]["canUseGoal"] = json!(goal);
        let caps = &mut session["capabilities"];
        caps["plan"] = json!(plan);
        caps["goal"] = json!(goal);
        if goal {
            caps["goalPause"] = json!(self.capabilities["goalPause"] == true);
            caps["goalPauseStops"] = json!(self.capabilities["goalPauseStops"] == true);
            caps["goalResume"] = json!(self.can_resume_goal());
            caps["goalEdit"] = json!(self.capabilities["goalEdit"] == true);
            session["goal"] = json!(self.goal);
        }
    }

    pub(super) fn validate_goal(&self, change: &GoalChange) -> Result<()> {
        ensure!(self.capabilities["goal"] == true, CHANGED);
        let current = self.goal.as_ref();
        let permitted = match change {
            GoalChange::Set { objective } => {
                self.can_send
                    && valid_objective(objective)
                    && current.is_none_or(|goal| goal.status == Phase::Complete)
            }
            GoalChange::Pause { expected } => {
                current == Some(expected)
                    && expected.status == Phase::Active
                    && self.capabilities["goalPause"] == true
            }
            GoalChange::Resume { expected } => current == Some(expected) && self.can_resume_goal(),
            GoalChange::Edit {
                expected,
                objective,
            } => {
                current == Some(expected)
                    && expected.status == Phase::Paused
                    && self.capabilities["goalEdit"] == true
                    && valid_objective(objective)
            }
            GoalChange::Clear { expected } => current == Some(expected),
        };
        ensure!(permitted, CHANGED);
        Ok(())
    }

    pub(super) fn switch_for(&self, operation: &Operation) -> Result<Option<Mode>> {
        let requested = match operation {
            Operation::Send(message) => message.mode,
            Operation::Goal(GoalChange::Set { .. } | GoalChange::Resume { .. }) => {
                Some(Mode::Default)
            }
            _ => None,
        };
        let switch = requested.filter(|mode| *mode != self.mode);
        ensure!(
            switch.is_none() || self.idle && self.capabilities["plan"] == true,
            CHANGED
        );
        Ok(switch)
    }

    pub(super) fn confirmed_mode(&self, before: &Self, mode: Mode) -> bool {
        // A plan command may append its own log entry, but may not start a turn.
        self.ready
            && self.idle
            && self.owner == before.owner
            && self.turn == before.turn
            && self.mode == mode
            && self.goal == before.goal
            && self.capabilities == before.capabilities
            && self.can_send == before.can_send
    }

    pub fn confirms_goal(&self, before: &Self, change: &GoalChange) -> bool {
        if !self.ready || self.owner != before.owner || self.capabilities["goal"] != true {
            return false;
        }
        let Some(goal) = &self.goal else {
            return matches!(change, GoalChange::Clear { .. });
        };
        let advanced = |expected: &ExpectedGoal| {
            expected.goal_id == goal.goal_id && goal.revision > expected.revision
        };
        match change {
            GoalChange::Set { objective } => {
                self.mode == Mode::Default
                    && goal.objective == objective.trim()
                    && goal.status == Phase::Active
                    && before
                        .goal
                        .as_ref()
                        .is_none_or(|old| old.goal_id != goal.goal_id)
            }
            GoalChange::Pause { expected } => {
                advanced(expected)
                    && goal.objective == expected.objective
                    && goal.status == Phase::Paused
            }
            GoalChange::Resume { expected } => {
                advanced(expected)
                    && self.mode == Mode::Default
                    && goal.objective == expected.objective
                    && goal.status == Phase::Active
            }
            GoalChange::Edit {
                expected,
                objective,
            } => {
                advanced(expected)
                    && goal.objective == objective.trim()
                    && goal.status == Phase::Paused
            }
            GoalChange::Clear { .. } => false,
        }
    }
}
