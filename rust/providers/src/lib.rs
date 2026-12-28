pub mod antigravity;
pub mod deepseek;
pub mod git;
pub mod notifications;
pub mod terminals;
pub mod updates;
pub mod workspace;

pub use bridge_claude::control as claude_control;
pub use bridge_claude::{
    ClaudeAccess, ClaudeApproval, ClaudeApprovalResponse, ClaudeCapabilities, ClaudeCliRuntime,
    ClaudeCliStore, ClaudeCompletionScanner, ClaudeControlSnapshot, ClaudeCreateTarget,
    ClaudeDetail, ClaudeHistory, ClaudeLaunchModel, ClaudeList, ClaudeMessage, ClaudeModelCatalog,
    ClaudeRuntimeEvent, ClaudeRuntimeStatus, ClaudeSession, ClaudeTurn, claude_ssh_scope,
    sanitize_model_catalog,
};
