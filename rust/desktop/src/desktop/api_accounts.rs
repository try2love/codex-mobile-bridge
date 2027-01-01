//! The native identity, legacy rows and editable API accounts have separate
//! owners. The original editor only saves private rows. Selecting one is a
//! separate operation with a fresh host-issued ticket.
use super::{Console, append_legacy_account_rows, valid_account_entry};
use crate::client_profiles::ClientProfiles;
use anyhow::{Context, Result, ensure};
use bridge_codex::{
    Codex,
    accounts::{api_models, readonly_accounts_snapshot, valid_model_id},
};
use bridge_storage::{ApiArchive, ApiArchiveChange, ApiDraft, read_legacy_account_index};
use serde_json::{Value, json};
use sha2::{Digest, Sha256};
use std::{
    path::Path,
    time::{SystemTime, UNIX_EPOCH},
};
use tokio::task::spawn_blocking;

mod discovery;
#[cfg(windows)]
use super::client_accounts::native::codex;
pub(super) use discovery::Scan;

pub(super) fn runtime_source(entry: &str) -> bridge_domain::Source {
    if entry == "desktop" {
        bridge_domain::Source::Desktop
    } else {
        bridge_domain::Source::Cli
    }
}

pub(super) fn scope(profiles: &ClientProfiles, entry: &str) -> Result<[u8; 32]> {
    let identity = profiles.account_home(entry)?;
    archive_scope(entry, &identity)
}

fn archive_scope(
    entry: &str,
    identity: &bridge_platform::LocalDirectoryIdentity,
) -> Result<[u8; 32]> {
    let mut digest = Sha256::new();
    digest.update(b"codex-mobile-bridge:codex-api-archive:v1\0");
    digest.update(serde_json::to_vec(&(
        entry,
        &identity.canonical_path,
        &identity.object_id,
    ))?);
    Ok(digest.finalize().into())
}

fn append_archive(snapshot: &mut Value, archive: ApiArchive) -> Result<()> {
    snapshot["apiArchiveRevision"] = json!(archive.revision());
    snapshot["apiArchiveScan"] = json!(true);
    let rows = snapshot["accounts"]
        .as_array_mut()
        .context("缺少本机账号列表")?;
    for row in archive.into_rows() {
        rows.push(json!({
            "id":row.id, "name":row.name, "kind":"api", "baseUrl":row.base_url,
            "model":row.model, "apiArchive":true, "saved":true, "readOnly":false,
        }));
    }
    Ok(())
}

#[cfg(windows)]
impl ClientProfiles {
    // Removing the registration would orphan its sealed native login. Called
    // under the same profile writer lock as the file switch.
    pub(crate) fn check_codex_detach(&self, entry: &str, home: &Path) -> Result<()> {
        let journal = bridge_storage::AccountSwitchJournal::open(&self.directory)?;
        ensure!(
            !journal.has_pending_codex_switch()?,
            "请先核对上次 Codex 切换"
        );
        if crate::verified_path::directory_metadata(home)?.is_some() {
            let dir = crate::client_profiles::directory_identity(home)?;
            let key = archive_scope(entry, &dir)?;
            ensure!(
                journal.codex_selection(key)?.is_none(),
                "请先切回原生接入，再移除或更换 Codex 目录"
            );
        }
        Ok(())
    }
}

fn unavailable_identity() -> Value {
    json!({
        "readOnlySnapshot":true, "readOnlyDetails":[], "current":{"status":"unknown"},
        "activeId":null, "loginAccount":null, "accounts":[],
        "canManageDesktop":false, "canSwitch":false, "managementRevision":null
    })
}

impl Console {
    pub(super) async fn account_snapshot_at(&self, home: &Path, entry: &str) -> Result<Value> {
        let codex = Codex::new(home.to_owned()).with_account_source(runtime_source(entry));
        let identity = if entry == "desktop" {
            codex.identity_snapshot().await
        } else {
            codex.verified_identity_snapshot().await
        };
        let mut snapshot = match identity {
            Ok(identity) => readonly_accounts_snapshot(&identity)?,
            Err(_) => unavailable_identity(),
        };
        let entry = entry.to_owned();
        let profiles = self.local_profiles();
        #[cfg(windows)]
        let (reviews, receipts) = (self.native_accounts.clone(), self.receipts.clone());
        #[cfg(windows)]
        let initialization = self.codex_initialization.clone();
        #[cfg(any(windows, target_os = "linux", target_os = "macos"))]
        let home = home.to_owned();
        spawn_blocking(move || {
            let target = scope(&profiles, &entry)?;
            #[cfg(windows)]
            let mut choices = codex::Choices::default();
            if entry == "desktop" {
                if let Some(legacy) = profiles.legacy.as_ref() {
                    let accounts = legacy.join("accounts");
                    let saved = read_legacy_account_index(&accounts)?;
                    #[cfg(windows)]
                    let states = choices
                        .inspect(&profiles, &accounts, &saved)
                        .unwrap_or_default();
                    #[cfg(not(windows))]
                    let states =
                        bridge_storage::read_legacy_account_credential_states(&accounts, &saved)
                            .unwrap_or_default();
                    append_legacy_account_rows(&mut snapshot, &states, saved)?;
                }
            } else {
                let resolved = profiles.resolve_codex(&entry)?;
                snapshot["scope"] = json!("profile");
                snapshot["scopeLabel"] = json!(resolved.label);
                snapshot["codexHome"] = json!(resolved.home);
            }
            let archive = ApiArchive::read(&profiles.directory, target)?;
            append_archive(&mut snapshot, archive)?;
            #[cfg(windows)]
            reviews.codex_summary(&profiles, &entry, target, &receipts, choices, &mut snapshot);
            #[cfg(any(windows, target_os = "linux", target_os = "macos"))]
            if entry == "desktop" {
                snapshot["desktopRuntime"] = super::codex_hosted::snapshot(&home);
                #[cfg(windows)]
                if let Ok(initialization) = initialization.lock() {
                    initialization.project(&mut snapshot["desktopRuntime"]);
                }
            }
            ensure!(
                scope(&profiles, &entry)? == target,
                "账号配置已变化，请刷新列表"
            );
            Ok(snapshot)
        })
        .await?
    }

    pub(super) async fn api_archive_action(&self, mut request: Value) -> Result<Value> {
        let fields = request.as_object_mut().context("API 档案请求无效")?;
        let entry = fields.remove("entry").context("缺少账号入口")?;
        ensure!(valid_account_entry(&entry), "账号入口无效");
        let entry = entry.as_str().context("账号入口无效")?.to_owned();
        let revision = fields
            .remove("expectedRevision")
            .and_then(|value| value.as_str().map(String::from))
            .context("请刷新 API 档案")?;
        ensure!(
            revision.len() == 64 && revision.bytes().all(|b| b.is_ascii_hexdigit()),
            "API 档案版本无效"
        );
        #[cfg(windows)]
        if matches!(request["action"].as_str(), Some("switch" | "recover")) {
            return self.codex_select(entry, revision, request).await;
        }
        if request["action"] == "scan"
            || request["action"] == "import"
            || request.get("candidateId").is_some()
        {
            return self.api_discovery(entry, revision, request).await;
        }
        if matches!(request["action"].as_str(), Some("models" | "details")) {
            return self.archive_models(entry, revision, request).await;
        }
        let change: ApiArchiveChange =
            serde_json::from_value(request).context("API 档案操作无效")?;
        if let ApiArchiveChange::AddApi { model, .. } = &change {
            ensure!(valid_model_id(model), "请填写有效模型 ID");
        }
        let guard = self.acquire_write_gate().await;
        let profiles = self.local_profiles();
        spawn_blocking(move || {
            let _write = guard;
            let target = scope(&profiles, &entry)?;
            #[cfg(windows)]
            let protected = codex::protected_id(&change);
            let updated =
                ApiArchive::update(&profiles.directory, target, &revision, change, || {
                    ensure!(scope(&profiles, &entry)? == target, "账号入口已变化");
                    #[cfg(windows)]
                    codex::protect_archive(&profiles.directory, target, protected.as_deref())?;
                    Ok(())
                })?;
            // The acknowledgement only replaces editable rows. A failed native
            // RPC after a durable commit must not turn a save into a retry.
            let mut response = json!({"apiArchiveOnly":true,"accounts":[]});
            append_archive(&mut response, updated)?;
            Ok(response)
        })
        .await?
    }

    async fn archive_models(
        &self,
        entry: String,
        revision: String,
        mut request: Value,
    ) -> Result<Value> {
        let _permit = self
            .status_reads
            .try_acquire()
            .context("本机读取请求过多，请稍后重试")?;
        let profiles = self.local_profiles();
        let (target, id, connection) = {
            let profiles = profiles.clone();
            let entry = entry.clone();
            let revision = revision.clone();
            spawn_blocking(move || -> Result<_> {
                let target = scope(&profiles, &entry)?;
                let archive = ApiArchive::read(&profiles.directory, target)?;
                archive.require_revision(&revision)?;
                let fields = request.as_object_mut().context("模型请求无效")?;
                let action = fields.remove("action").context("缺少模型操作")?;
                let (id, connection) = if action == "models" {
                    let draft: ApiDraft =
                        serde_json::from_value(request).context("模型草稿无效")?;
                    (None, archive.draft_connection(draft)?)
                } else {
                    ensure!(
                        fields
                            .keys()
                            .all(|key| matches!(key.as_str(), "section" | "id" | "refresh"))
                            && request["section"] == "models"
                            && request.get("refresh").is_none_or(Value::is_boolean),
                        "API 档案仅支持查询模型"
                    );
                    let id = request["id"].as_str().context("缺少 API 档案标识")?;
                    (Some(id.to_owned()), archive.saved_connection(id)?)
                };
                ensure!(scope(&profiles, &entry)? == target, "账号入口已变化");
                Ok((target, id, connection))
            })
            .await??
        };
        let models = api_models(&connection.base_url, &connection.key).await?;
        drop(connection);
        spawn_blocking(move || {
            ensure!(scope(&profiles, &entry)? == target, "账号入口已变化");
            let archive = ApiArchive::read(&profiles.directory, target)?;
            archive.require_revision(&revision)?;
            let Some(id) = id else {
                let ids: Vec<_> = models.into_iter().map(|model| model.id).collect();
                return Ok(json!({"models":ids}));
            };
            let updated = SystemTime::now().duration_since(UNIX_EPOCH)?.as_secs();
            let mut response = json!({"apiArchiveOnly":true,"accounts":[]});
            append_archive(&mut response, archive)?;
            let selected = response["accounts"]
                .as_array_mut()
                .and_then(|rows| rows.iter_mut().find(|row| row["id"] == id))
                .context("找不到 API 档案")?;
            selected["details"] =
                json!({"models":{"status":"ready","models":models,"cache":{"updatedAt":updated}}});
            Ok(response)
        })
        .await?
    }
}

#[cfg(test)]
mod tests {
    use super::super::{Console, tests::serve_models};
    use bridge_storage::Directory;
    use serde_json::{Value, json};

    #[tokio::test]
    async fn offline_codex_api_archive_isolates_entries_replaced_dirs_and_legacy_rows()
    -> anyhow::Result<()> {
        let root = tempfile::tempdir()?;
        let codex_home = root.path().join("codex-default");
        let work_home = root.path().join("codex-work");
        let legacy = root.path().join("legacy");
        std::fs::create_dir_all(codex_home.join("sessions"))?;
        std::fs::create_dir_all(work_home.join("sessions"))?;
        std::fs::create_dir_all(legacy.join("accounts/aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa"))?;
        let legacy_index = serde_json::to_vec(&json!({"accounts":[{
            "id":"aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa",
            "kind":"api",
            "name":"Legacy API",
            "baseUrl":"https://legacy.example.test/v1",
            "model":"legacy-model"
        }]}))?;
        let legacy_secret = br#"{"key":"legacy-secret-api-key"}"#.to_vec();
        std::fs::write(legacy.join("accounts/index.json"), &legacy_index)?;
        std::fs::write(
            legacy.join("accounts/aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa/api.json"),
            &legacy_secret,
        )?;
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            for path in [
                legacy.as_path(),
                &legacy.join("accounts"),
                &legacy.join("accounts/aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa"),
            ] {
                std::fs::set_permissions(path, std::fs::Permissions::from_mode(0o700))?;
            }
            for path in [
                &legacy.join("accounts/index.json"),
                &legacy.join("accounts/aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa/api.json"),
            ] {
                std::fs::set_permissions(path, std::fs::Permissions::from_mode(0o600))?;
            }
        }

        let directory = Directory::open(root.path().join("profile"))?;
        let mut console = Console::new(directory.clone(), codex_home.clone())?;
        console.set_legacy_data_dir(Some(legacy.clone()));

        // Offline daemon does not break list; active status is unknown, legacy row stays readOnly.
        let list = console
            .action("accounts", json!({"entry":"desktop","action":"list"}))
            .await?;
        assert_eq!(list["readOnlySnapshot"], true);
        assert_eq!(list["current"]["status"], "unknown");
        assert_eq!(list["canSwitch"], false);
        assert_eq!(
            list["accounts"][0]["id"],
            "aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa"
        );
        assert_eq!(list["accounts"][0]["readOnly"], true);
        let rev0 = list["apiArchiveRevision"].as_str().unwrap().to_owned();

        let (url, requests) =
            serve_models(r#"{"data":[{"id":"route/model-1","display_name":"Route One"}]}"#).await?;
        let base_url = format!("{url}/v1");
        assert!(requests.is_empty());

        // Add private API archive row on desktop entry.
        let added = console
            .action(
                "accounts",
                json!({
                    "entry":"desktop",
                    "expectedRevision":rev0,
                    "action":"addApi",
                    "name":"Private API",
                    "baseUrl":base_url,
                    "apiKey":"private-secret-key",
                    "model":"route/model-1"
                }),
            )
            .await?;
        assert_eq!(added["apiArchiveOnly"], true);
        assert!(!added.to_string().contains("private-secret-key"));
        assert!(requests.is_empty(), "saving never contacts upstream");
        let rev1 = added["apiArchiveRevision"].as_str().unwrap().to_owned();
        let saved_id = added["accounts"][0]["id"].as_str().unwrap().to_owned();
        assert_eq!(added["accounts"][0]["apiArchive"], true);
        assert_eq!(added["accounts"][0]["readOnly"], false);

        // Stale revision or attempts to mutate legacy row fail closed.
        assert!(
            console
                .action(
                    "accounts",
                    json!({
                        "entry":"desktop",
                        "expectedRevision":rev0,
                        "action":"rename",
                        "id":saved_id,
                        "name":"Stale"
                    }),
                )
                .await
                .is_err()
        );
        assert!(
            console
                .action(
                    "accounts",
                    json!({
                        "entry":"desktop",
                        "expectedRevision":rev1,
                        "action":"delete",
                        "id":"aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa"
                    }),
                )
                .await
                .is_err()
        );

        // Explicit draft and saved model queries hit upstream only when requested and redact keys.
        let draft_models = console
            .action(
                "accounts",
                json!({
                    "entry":"desktop",
                    "expectedRevision":rev1,
                    "action":"models",
                    "id":saved_id,
                    "baseUrl":base_url,
                    "apiKey":""
                }),
            )
            .await?;
        assert_eq!(draft_models["models"], json!(["route/model-1"]));
        assert_eq!(requests.len(), 1);
        assert!(
            console
                .action(
                    "accounts",
                    json!({
                        "entry":"desktop",
                        "expectedRevision":rev1,
                        "action":"models",
                        "id":saved_id,
                        "baseUrl":"https://changed.example.test/v1",
                        "apiKey":""
                    }),
                )
                .await
                .is_err()
        );

        let saved_details = console
            .action(
                "accounts",
                json!({
                    "entry":"desktop",
                    "expectedRevision":rev1,
                    "action":"details",
                    "id":saved_id,
                    "section":"models"
                }),
            )
            .await?;
        assert_eq!(saved_details["apiArchiveOnly"], true);
        assert_eq!(
            saved_details["accounts"][0]["details"]["models"]["status"],
            "ready"
        );
        assert_eq!(
            saved_details["accounts"][0]["details"]["models"]["models"][0]["id"],
            "route/model-1"
        );
        assert_eq!(requests.len(), 2);

        // Register independent Codex profile and verify separate archive scope.
        let registration = console
            .action(
                "desktopSessions",
                json!({
                    "action":"client-profiles",
                    "operation":"save",
                    "family":"codex",
                    "kind":"codex-local",
                    "label":"Work Codex",
                    "home":work_home
                }),
            )
            .await?;
        let work_entry = registration["entry"].as_str().unwrap().to_owned();
        let work_list = console
            .action("accounts", json!({"entry":work_entry,"action":"list"}))
            .await?;
        assert_eq!(work_list["scope"], "profile");
        assert_eq!(work_list["scopeLabel"], "Work Codex");
        assert_eq!(work_list["accounts"], json!([]));

        // Reopen console and verify persistence; replacing directory invalidates old archive scope.
        let reopened = Console::new(Directory::open(directory.root())?, codex_home.clone())?;
        let after_reopen = reopened
            .action("accounts", json!({"entry":"desktop","action":"list"}))
            .await?;
        assert_eq!(after_reopen["accounts"][0]["id"], saved_id);

        let moved = root.path().join("codex-default-old");
        std::fs::rename(&codex_home, &moved)?;
        std::fs::create_dir_all(codex_home.join("sessions"))?;
        let after_replace = reopened
            .action("accounts", json!({"entry":"desktop","action":"list"}))
            .await?;
        assert_eq!(after_replace["accounts"], json!([]));

        // Legacy archive files remain byte-for-byte untouched.
        assert_eq!(
            std::fs::read(legacy.join("accounts/index.json"))?,
            legacy_index
        );
        assert_eq!(
            std::fs::read(legacy.join("accounts/aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa/api.json"))?,
            legacy_secret
        );
        let _ = Value::Null;
        Ok(())
    }
}
