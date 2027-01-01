//! Local Claude Code entries belong to the CLI profile selected by the host.
//! Desktop library entries, WSL profiles and native session owners are separate.
use super::{
    ApiArchive, ApiArchiveChange, ApiDraft, ClientApiProtocol, ClientApiSettings, Console, models,
    take_string,
};
use crate::{client_profiles::directory_identity, verified_path::read_verified_file};
use anyhow::{Context, Result, bail, ensure};
use bridge_providers::ClaudeCliStore;
use serde::Deserialize;
use serde_json::{Value, json};
use sha2::{Digest, Sha256};
use std::{
    collections::HashSet,
    path::{Path, PathBuf},
};
use tokio::task::spawn_blocking;
use zeroize::Zeroizing;

#[cfg(windows)]
mod windows;
#[cfg(windows)]
pub(super) use windows::{Review, SyncTarget};

#[derive(Deserialize)]
#[serde(
    tag = "action",
    rename_all = "camelCase",
    rename_all_fields = "camelCase",
    deny_unknown_fields
)]
enum Change {
    SaveApi {
        id: Option<String>,
        name: String,
        base_url: String,
        api_key: Zeroizing<String>,
        #[serde(default)]
        model: String,
        auth_scheme: String,
    },
    Rename {
        id: String,
        name: String,
    },
    Delete {
        id: String,
    },
}

impl Change {
    fn into_archive(self) -> Result<ApiArchiveChange> {
        Ok(match self {
            Self::SaveApi {
                id,
                name,
                base_url,
                api_key,
                model,
                auth_scheme,
            } => {
                let protocol = match auth_scheme.as_str() {
                    "x-api-key" => ClientApiProtocol::ClaudeCliKey,
                    "bearer" => ClientApiProtocol::ClaudeCliBearer,
                    _ => bail!("Claude API 认证方式无效"),
                };
                let models = if model.is_empty() {
                    Vec::new()
                } else {
                    vec![model]
                };
                ApiArchiveChange::SaveClientApi {
                    name,
                    draft: ApiDraft {
                        id,
                        base_url,
                        api_key,
                    },
                    settings: ClientApiSettings {
                        protocol,
                        models,
                        library: None,
                    },
                }
            }
            Self::Rename { id, name } => ApiArchiveChange::Rename { id, name },
            Self::Delete { id } => ApiArchiveChange::Delete { id },
        })
    }
}

fn scope(home: &Path) -> Result<[u8; 32]> {
    ensure!(home.is_absolute(), "Claude Code 配置目录必须是绝对路径");
    let identity = directory_identity(home).context("Claude Code 配置目录不可用")?;
    let mut hash = Sha256::new();
    hash.update(b"codex-mobile-bridge:claude-cli-api:v1\0");
    hash.update(serde_json::to_vec(&(
        identity.canonical_path,
        identity.object_id,
    ))?);
    Ok(hash.finalize().into())
}

#[derive(Deserialize)]
struct LegacyIndex {
    claude: Vec<LegacyRow>,
}

#[derive(Deserialize)]
struct LegacyRow {
    id: String,
    name: String,
    kind: String,
    directory: PathBuf,
}

// Neither the old selection nor paths to secret files authorize any operation.
fn legacy_rows(root: &Path, home: &Path) -> Result<Vec<Value>> {
    let base = root.join("cli-access");
    let parent = directory_identity(&base)?;
    let bytes = read_verified_file(
        &base.join("index.json"),
        Some(&parent),
        2 * 1024 * 1024,
        "CLI 接入索引",
    )?
    .context("找不到 CLI 接入索引")?;
    let index: LegacyIndex = serde_json::from_slice(&bytes)?;
    ensure!(index.claude.len() <= 1000);
    let identity = directory_identity(home)?;
    let mut ids = HashSet::new();
    let mut rows = Vec::new();
    for row in index.claude {
        if row.directory != home && row.directory != Path::new(&identity.canonical_path) {
            continue;
        }
        ensure!(
            row.id.len() == 32
                && row
                    .id
                    .bytes()
                    .all(|c| c.is_ascii_hexdigit() && !c.is_ascii_uppercase())
                && ids.insert(row.id.clone())
        );
        ensure!(
            matches!(row.kind.as_str(), "api" | "native")
                && !row.name.trim().is_empty()
                && row.name.chars().count() <= 80
                && !row.name.chars().any(char::is_control)
        );
        rows.push(json!({"id":format!("legacy:{}",row.id),"name":row.name,"kind":row.kind,"readOnly":true}));
    }
    Ok(rows)
}

fn summary(
    home: &Path,
    legacy: Option<&Path>,
    archive: ApiArchive,
    #[cfg(windows)] reviews: &super::native::Reviews,
) -> Result<Value> {
    let revision = archive.revision().to_owned();
    let mut accounts = Vec::new();
    let mut data = json!({"apiArchiveRevision":revision,"activeId":null,
        "sharedWithDesktop":false,"canSwitch":false,"canImport":false,"available":true});
    #[cfg(windows)]
    {
        if let Some(row) = archive.claude_cli_native() {
            accounts.push(json!({"id":row.id,"name":row.name,"kind":"native"}));
        }
        if reviews
            .review_cli(home, scope(home)?, &archive, &mut data)
            .is_err()
        {
            data["canImport"] = json!(false);
            data["canSwitch"] = json!(false);
            data["canRecover"] = json!(false);
        }
    }
    for row in archive.into_rows() {
        let settings = row.client.context("Claude CLI 档案类型无效")?;
        let scheme = match settings.protocol {
            ClientApiProtocol::ClaudeCliKey => "x-api-key",
            ClientApiProtocol::ClaudeCliBearer => "bearer",
            _ => bail!("Claude CLI 档案类型无效"),
        };
        accounts.push(json!({"id":row.id,"name":row.name,"kind":"api","baseUrl":row.base_url,
            "model":settings.models.first().map_or("", String::as_str),"authScheme":scheme,"keySaved":true}));
    }
    if let Some(root) = legacy
        && let Ok(rows) = legacy_rows(root, home)
    {
        accounts.extend(rows);
    }
    data["accounts"] = json!(accounts);
    Ok(json!({"claude":data}))
}

impl Console {
    pub(in crate::desktop) async fn claude_cli_access(&self, mut request: Value) -> Result<Value> {
        let home = ClaudeCliStore::from_environment().profile_dir().to_owned();
        let directory = self.directory.clone();
        let legacy = self.legacy_data_dir.clone();
        #[cfg(windows)]
        let reviews = self.native_accounts.clone();
        let project = move |home: &Path, archive: ApiArchive| {
            summary(
                home,
                legacy.as_deref(),
                archive,
                #[cfg(windows)]
                &reviews,
            )
        };
        let list = request["action"] == "list";
        if !list || request.get("provider").is_some() {
            ensure!(
                take_string(&mut request, "provider")? == "claude",
                "CLI 客户端无效"
            );
        }
        if list {
            ensure!(request == json!({"action":"list"}), "CLI 列表请求无效");
            let _permit = self
                .status_reads
                .try_acquire()
                .context("本机读取请求过多，请稍后重试")?;
            return spawn_blocking(move || {
                let Ok(key) = scope(&home) else {
                    return Ok(json!({"claude":{"accounts":[],"available":false,"canSwitch":false,"canImport":false}}));
                };
                let archive = ApiArchive::read(&directory, key)?;
                let result = project(&home, archive)?;
                ensure!(scope(&home)? == key, "Claude Code 配置目录已变化");
                Ok(result)
            }).await?;
        }
        let expected = take_string(&mut request, "expectedRevision")?;
        #[cfg(windows)]
        if matches!(
            request["action"].as_str(),
            Some("importCurrent" | "switch" | "recover")
        ) {
            let operation = take_string(&mut request, "action")?;
            let operation = if operation == "importCurrent" {
                ensure!(request["name"].is_string(), "请填写接入名称");
                "import-current"
            } else {
                ensure!(
                    request
                        .as_object_mut()
                        .and_then(|object| object.remove("confirmed"))
                        == Some(json!(true)),
                    "请确认 Claude Code 接入操作"
                );
                &operation
            };
            let action =
                super::native::Action::parse(super::ClientFamily::Claude, operation, request)?;
            let archive = self
                .change_cli_selection(home.clone(), expected, action)
                .await
                .context("无法确认 Claude Code 接入，请刷新并核对当前状态")?;
            return spawn_blocking(move || project(&home, archive)).await?;
        }
        if matches!(request["action"].as_str(), Some("models" | "test")) {
            let _permit = self
                .status_reads
                .try_acquire()
                .context("本机读取请求过多，请稍后重试")?;
            let id = take_string(&mut request, "id")?;
            let show_models = take_string(&mut request, "action")? == "models";
            ensure!(
                request == json!({})
                    || request == json!({"refresh":true})
                    || request == json!({"refresh":false}),
                "模型查询参数无效"
            );
            let (key, connection, protocol) = spawn_blocking({
                let home = home.clone();
                let directory = directory.clone();
                let expected = expected.clone();
                let id = id.clone();
                move || -> Result<_> {
                    let key = scope(&home)?;
                    let archive = ApiArchive::read(&directory, key)?;
                    archive.require_revision(&expected)?;
                    let (_, connection, settings) = archive.saved_client_api(&id)?;
                    ensure!(
                        matches!(
                            settings.protocol,
                            ClientApiProtocol::ClaudeCliKey | ClientApiProtocol::ClaudeCliBearer
                        ),
                        "CLI 接入类型无效"
                    );
                    ensure!(scope(&home)? == key, "Claude Code 配置目录已变化");
                    Ok((key, connection, settings.protocol))
                }
            })
            .await??;
            let catalog = models(connection, protocol).await?;
            return spawn_blocking(move || {
                let archive = ApiArchive::read(&directory, key)?;
                archive.require_revision(&expected)?;
                let mut result = project(&home, archive)?;
                ensure!(scope(&home)? == key, "Claude Code 配置目录已变化");
                result["probe"] =
                    json!({"provider":"claude","id":id,"scope":"models","status":"reachable"});
                if show_models {
                    result["probe"]["models"] = json!(
                        catalog
                            .into_iter()
                            .map(|model| model.id)
                            .collect::<Vec<_>>()
                    );
                }
                Ok(result)
            })
            .await?;
        }
        let change = serde_json::from_value::<Change>(request)
            .map_err(|_| anyhow::anyhow!("Claude CLI 接入操作无效"))?
            .into_archive()?;
        let guard = self.acquire_write_gate().await;
        spawn_blocking(move || {
            let _guard = guard;
            let key = scope(&home)?;
            #[cfg(windows)]
            windows::protect_active(&home, &directory, &change)?;
            let archive = ApiArchive::update(&directory, key, &expected, change, || {
                ensure!(scope(&home)? == key, "Claude Code 配置目录已变化");
                #[cfg(windows)]
                ensure!(
                    !bridge_storage::AccountSwitchJournal::open(&directory)?.has_unresolved()?,
                    super::native::UNKNOWN
                );
                Ok(())
            })?;
            project(&home, archive)
        })
        .await?
    }
}
