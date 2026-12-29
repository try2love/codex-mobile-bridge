pub mod antigravity;
pub mod deepseek;
pub mod git;
pub mod notifications;
pub mod reset_outlook;
pub mod terminals;
pub mod updates;
pub mod workspace;

pub use bridge_claude::control as claude_control;
pub use bridge_claude::desktop as claude_desktop;
pub use bridge_claude::{
    ClaudeAccess, ClaudeAppliedSettings, ClaudeApproval, ClaudeApprovalResponse,
    ClaudeCapabilities, ClaudeCliRuntime, ClaudeCliStore, ClaudeCompletionScanner,
    ClaudeConnections, ClaudeControlSnapshot, ClaudeCreateTarget, ClaudeDetail, ClaudeHistory,
    ClaudeImage, ClaudeLaunchModel, ClaudeList, ClaudeMessage, ClaudeModelCatalog,
    ClaudeReleaseRequest, ClaudeRuntimeEvent, ClaudeRuntimeStatus, ClaudeSession,
    ClaudeSessionModels, ClaudeTurn, claude_ssh_scope, sanitize_model_catalog,
};
