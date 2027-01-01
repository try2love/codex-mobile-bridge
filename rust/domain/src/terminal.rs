//! A terminal is an explicit capability, separate from saved AI history.
use crate::ThreadProvenance;
use serde::{Deserialize, Serialize};
use uuid::Uuid;

#[derive(Clone, Copy, Debug, Default, Deserialize, Eq, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub enum Directory {
    #[default]
    Project,
    Home,
}

#[derive(Clone, Debug, Deserialize, Serialize)]
#[serde(
    tag = "action",
    rename_all = "camelCase",
    rename_all_fields = "camelCase",
    deny_unknown_fields
)]
pub enum Action {
    Inspect {
        directory: Directory,
    },
    Open {
        expected: ThreadProvenance,
        directory: Directory,
        cols: u16,
        rows: u16,
    },
    StartCommand {
        id: Uuid,
        expected: ThreadProvenance,
        directory: Directory,
        command: String,
    },
    Read {
        after: u64,
        wait_ms: u16,
    },
    Input {
        input_id: Uuid,
        data: String,
    },
    Resize {
        cols: u16,
        rows: u16,
    },
    Complete {
        text: String,
        selection_start: usize,
    },
    Close,
    StopCommand {
        after: u64,
    },
}

impl Action {
    pub fn valid(&self) -> bool {
        match self {
            Self::Open {
                expected,
                cols,
                rows,
                ..
            } => expected.validate_for_attach().is_ok() && dimensions(*cols, *rows),
            Self::StartCommand {
                id,
                expected,
                command,
                ..
            } => !id.is_nil() && expected.validate_for_attach().is_ok() && valid_command(command),
            Self::Resize { cols, rows } => dimensions(*cols, *rows),
            Self::Read { after, wait_ms } => *after <= 1_000_000_000_000 && *wait_ms <= 1000,
            Self::Input { input_id, data } => {
                !input_id.is_nil() && !data.is_empty() && data.len() <= 16 * 1024
            }
            Self::Complete {
                text,
                selection_start,
            } => text.len() <= 16 * 1024 && *selection_start <= text.encode_utf16().count(),
            Self::StopCommand { after } => *after <= 1_000_000_000_000,
            Self::Inspect { .. } | Self::Close => true,
        }
    }
}
pub fn valid_command(command: &str) -> bool {
    !command.trim().is_empty() && command.chars().count() <= 16 * 1024 && !command.contains('\0')
}

fn dimensions(cols: u16, rows: u16) -> bool {
    (2..=500).contains(&cols) && (2..=300).contains(&rows)
}

#[derive(Clone, Debug, Deserialize, Serialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct Info {
    pub target: ThreadProvenance,
    pub cwd: String,
    pub shell: String,
}

#[derive(Clone, Debug, Deserialize, Serialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct State {
    pub output: String,
    pub cursor: u64,
    pub reset: bool,
    pub truncated: bool,
    pub cwd: String,
    pub shell: String,
    pub running: bool,
    pub exit_code: Option<i32>,
    pub message: String,
}

#[derive(Clone, Debug, Deserialize, Serialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct Candidate {
    pub label: String,
    pub is_directory: bool,
    pub insert_text: String,
}

#[derive(Clone, Debug, Deserialize, Serialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct Completion {
    pub cwd: String,
    pub replace_start: usize,
    pub replace_end: usize,
    pub candidates: Vec<Candidate>,
    pub truncated: bool,
    pub common_prefix_insert_text: Option<String>,
}

#[derive(Clone, Debug, Deserialize, Serialize)]
#[serde(
    tag = "type",
    content = "value",
    rename_all = "camelCase",
    deny_unknown_fields
)]
pub enum Reply {
    Info(Info),
    State(State),
    Completion(Completion),
    Accepted,
    Resized,
    Closed,
    Rejected,
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn command_frames_require_a_target_nonempty_content_and_bounded_ids() {
        let expected = ThreadProvenance {
            thread_id: Uuid::new_v4(),
            source: crate::Source::Cli,
            provider: "openai".into(),
            cwd: crate::CanonicalPath::new("/project", crate::PathFlavor::Posix).unwrap(),
        };
        for command in ["", " \n", "x\0y"] {
            assert!(!valid_command(command));
        }
        assert!(valid_command(&"🙂".repeat(16 * 1024)));
        assert!(!valid_command(&"x".repeat(16 * 1024 + 1)));
        assert!(
            !Action::StartCommand {
                id: Uuid::nil(),
                expected: expected.clone(),
                directory: Directory::Project,
                command: "pwd".into()
            }
            .valid()
        );
        assert!(
            Action::StartCommand {
                id: Uuid::new_v4(),
                expected,
                directory: Directory::Home,
                command: "pwd".into()
            }
            .valid()
        );
        assert!(
            !Action::StopCommand {
                after: 1_000_000_000_001
            }
            .valid()
        );
    }
}
