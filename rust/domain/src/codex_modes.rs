use serde::{Deserialize, Serialize};

#[derive(Clone, Copy, Debug, Deserialize, Eq, PartialEq, Serialize)]
#[serde(rename_all = "lowercase")]
pub enum CollaborationMode {
    Default,
    Plan,
}

#[derive(Clone, Copy, Debug, Deserialize, Eq, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub enum GoalStatus {
    Active,
    Paused,
    Blocked,
    UsageLimited,
    BudgetLimited,
    Complete,
}

impl GoalStatus {
    pub fn can_pause(self) -> bool {
        matches!(
            self,
            Self::Active | Self::Blocked | Self::UsageLimited | Self::BudgetLimited
        )
    }

    pub fn can_resume(self) -> bool {
        matches!(self, Self::Paused | Self::UsageLimited)
    }
}

// The original composer sends the identity it rendered. Usage counters may
// change while a goal is running and are deliberately outside that identity.
#[derive(Clone, Debug, Deserialize, Eq, PartialEq, Serialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct ExpectedGoal {
    pub objective: String,
    pub status: GoalStatus,
    pub created_at: i64,
}

#[derive(Clone, Debug, Deserialize, Eq, PartialEq, Serialize)]
#[serde(tag = "action", rename_all = "camelCase", deny_unknown_fields)]
pub enum GoalChange {
    Create {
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
    Cancel {
        expected: ExpectedGoal,
    },
}

pub fn valid_objective(text: &str) -> bool {
    !text.trim().is_empty() && text.chars().count() <= 4000 && !text.contains('\0')
}

impl GoalChange {
    pub fn activates(&self) -> bool {
        matches!(self, Self::Create { .. } | Self::Resume { .. })
    }

    pub fn allowed(&self, current: Option<&ExpectedGoal>) -> bool {
        match self {
            Self::Create { objective } => {
                valid_objective(objective)
                    && current.is_none_or(|goal| goal.status == GoalStatus::Complete)
            }
            Self::Pause { expected } => current == Some(expected) && expected.status.can_pause(),
            Self::Resume { expected } => current == Some(expected) && expected.status.can_resume(),
            Self::Edit {
                expected,
                objective,
            } => {
                current == Some(expected)
                    && expected.status == GoalStatus::Paused
                    && valid_objective(objective)
            }
            Self::Cancel { expected } => current == Some(expected),
        }
    }

    pub fn confirmed(&self, current: Option<&ExpectedGoal>) -> bool {
        let Some(goal) = current else {
            return matches!(self, Self::Cancel { .. });
        };
        match self {
            Self::Create { objective } => {
                goal.objective == objective.trim() && goal.status == GoalStatus::Active
            }
            Self::Pause { expected } | Self::Resume { expected } => {
                let status = if self.activates() {
                    GoalStatus::Active
                } else {
                    GoalStatus::Paused
                };
                goal.created_at == expected.created_at
                    && goal.objective == expected.objective
                    && goal.status == status
            }
            Self::Edit { objective, .. } => {
                goal.objective == objective.trim() && goal.status == GoalStatus::Paused
            }
            Self::Cancel { .. } => false,
        }
    }
}
