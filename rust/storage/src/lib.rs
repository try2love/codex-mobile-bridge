mod account_index;
#[cfg(windows)]
pub use account_index::{read_legacy_account_management, read_legacy_codex_application};
mod account_switch;
mod api_archive;
mod auth_state;
mod client_profiles;
pub mod cloud;
#[cfg(any(target_os = "macos", target_os = "linux", all(test, unix)))]
mod credential_vault;
pub mod device_info;
mod harness_config;
pub mod harness_credentials;
mod json_object;
mod legacy;
mod preferences;
mod profile;
mod project_registry;
mod receipts;
mod registration_file;
mod saved_account;
pub mod session_transfer;
mod transfer_usage;
mod wsl_model_catalog;
mod wsl_profiles;
mod wsl_targets;
#[cfg(windows)]
mod zcode_login_dpapi;
#[cfg(any(windows, target_os = "macos", target_os = "linux", all(test, unix)))]
mod zcode_login_model;
#[cfg(windows)]
mod zcode_login_store;
#[cfg(any(target_os = "macos", target_os = "linux", all(test, unix)))]
mod zcode_login_unix;

pub use account_index::{LegacyAccountManagement, LegacyAccountRow, read_legacy_account_index};
#[cfg(windows)]
pub use account_switch::CodexSwitchBackup;
pub use account_switch::{
    AccountSwitchJournal, AccountSwitchPhase, AccountSwitchReservation, AccountSwitchSnapshot,
    AccountSwitchUnresolved,
};
pub use api_archive::{
    ApiArchive, ApiArchiveChange, ApiConnection, ApiDraft, ClaudeLibraryEntry, ClientApiProtocol,
    ClientApiSettings, DEEPSEEK_API_URL, SavedApiRow,
};
#[cfg(windows)]
pub use api_archive::{ClaudeCliEnvironment, ClaudeCliNative};
pub use auth_state::AuthStateStore;
pub use client_profiles::{ClientFamily, ClientProfile};
pub use harness_config::{HarnessConfig, HarnessConfigStore};
pub use json_object::unique_json_object;
pub use legacy::{legacy_data_dir_from_config_root, migrate_legacy_profile};
pub use preferences::{
    ClientApplications, DesktopTheme, DisplayChange, DisplayPreferences, DisplaySnapshot,
    DisplayWriteError, FileTransferSettings, ResetSettings, ResetWatch,
};
pub use profile::*;
pub use project_registry::{ProjectEntry, ProjectRegistry};
pub use receipts::{
    AntigravityQueue, ClaudeOperationReceipt, CodexLaunchReservation, CreationReservation, Journal,
    QueueChange, QueueMode,
};
pub use saved_account::{
    LegacyApiAccount, LegacyChatGptAccount, LegacyCredential, LegacyCredentialState,
    LegacyTokenOwner, inspect_legacy_account_credentials, read_legacy_account_credential_states,
    read_legacy_api_account, read_legacy_chatgpt_account,
};
pub use transfer_usage::{TransferUsageRecord, TransferUsageStore};
pub use wsl_model_catalog::{ModelCatalogRecord, ModelCatalogRecord as WslModelCatalogRecord};
pub use wsl_profiles::WslProfile;
pub use wsl_targets::{WslTarget, WslTargetRegistry, read_legacy_wsl_targets, wsl_target_id};
#[cfg(windows)]
pub use zcode_login_dpapi::{protect_zcode_login, unprotect_zcode_login};
#[cfg(windows)]
pub use zcode_login_store::{
    ZcodeLoginSecret, ZcodeLoginStatus, ZcodeLoginWriteGuard, clear_zcode_login_guarded,
    read_zcode_login_status, save_zcode_login, save_zcode_login_guarded, with_zcode_login,
    zcode_login_path,
};
#[cfg(any(target_os = "macos", target_os = "linux"))]
pub use zcode_login_unix::{
    ZcodeLoginSecret, ZcodeLoginStatus, ZcodeLoginWriteGuard, clear_zcode_login_guarded,
    read_zcode_login_status, save_zcode_login, save_zcode_login_guarded, with_zcode_login,
    zcode_login_path,
};
