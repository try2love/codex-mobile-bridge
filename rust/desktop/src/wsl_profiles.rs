//! Original desktop client-profiles and wslAccounts actions. The renderer
//! chooses a directory only on registration. Later reads require the saved ID.
use crate::{
    client_profiles::ClientProfiles,
    desktop::wsl_import::{Import, Prepared, Sources},
    remote::RemoteAccess,
};
use anyhow::{Context, Result, ensure};
use bridge_domain::WslProvider;
use bridge_storage::{Directory, WslProfile};
use bridge_transport::{WslAccountChange, WslAccountSummary, WslProfileOperation, WslProfileProof};
use serde::Deserialize;
use serde_json::{Value, json};
use std::{collections::HashSet, sync::Arc};
use tokio::sync::Mutex;

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Registration {
    action: String,
    operation: String,
    family: WslProvider,
    kind: String,
    distribution: String,
    user: String,
    home: String,
    label: String,
}

impl Registration {
    fn parse(value: Value) -> Result<(WslProvider, WslProfile)> {
        let request: Self = serde_json::from_value(value).context("WSL 客户端保存请求无效")?;
        ensure!(
            request.action == "client-profiles"
                && request.operation == "save"
                && request.kind == "wsl-cli",
            "WSL 客户端保存操作无效"
        );
        let profile = WslProfile::new(
            request.family,
            &request.distribution,
            &request.user,
            &request.home,
            &request.label,
        )?;
        Ok((request.family, profile))
    }
}

pub(super) async fn register(
    profiles: ClientProfiles,
    remote: &RemoteAccess,
    value: Value,
    gate: Arc<Mutex<()>>,
) -> Result<Value> {
    let (provider, requested) = Registration::parse(value)?;
    ensure!(profiles.wsl_supported, "当前桌面包没有可核验的 WSL 助手");
    let proof = remote
        .wsl_profile(provider, &requested, WslProfileOperation::Register, false)
        .await?
        .context("WSL 发行版未运行，请先启动后再保存")?;
    let write = gate.lock_owned().await;
    tokio::task::spawn_blocking(move || {
        let _write = write;
        persist(&profiles, provider, &requested, proof)
    })
    .await?
}

fn persist(
    profiles: &ClientProfiles,
    provider: WslProvider,
    requested: &WslProfile,
    proof: WslProfileProof,
) -> Result<Value> {
    ensure!(
        proof.provider == provider && proof.user == requested.user && proof.accounts.is_none(),
        "WSL 核验结果与登记请求不一致"
    );
    let profile = WslProfile::new(
        provider,
        &requested.distribution,
        &proof.user,
        &proof.directory,
        &requested.label,
    )?;
    let id = profile.id.clone();
    profiles
        .directory
        .add_wsl_profile(provider, profile, profiles.legacy.as_deref(), || {
            profiles.check_wsl_mapping(&requested.distribution, &proof.windows_directory)
        })?;
    // WSL save returns only the entry. Opening an account panel is a separate action.
    Ok(json!({"entry":id}))
}

pub(super) fn append_clients(
    directory: &Directory,
    clients: &mut Vec<Value>,
) -> Result<(), &'static str> {
    let mut invalid = false;
    for (provider, kind, name) in [
        (WslProvider::Codex, "wsl-cli", "WSL Codex CLI"),
        (WslProvider::Claude, "wsl-claude-cli", "WSL Claude Code"),
    ] {
        let Ok(entries) = directory.wsl_profiles(provider) else {
            invalid = true;
            continue;
        };
        for profile in entries {
            clients.push(json!({
                "id":profile.id, "kind":kind, "name":profile.label, "icon":provider,
                "family":provider, "description":format!("{name} · {}",profile.distribution),
                "configured":true, "bindingMode":"manual", "accountNotice":"WSL 账号与接入",
                "setupStatus":"registered", "enabled":false, "selectable":false,
                "connected":false, "running":null, "connectionState":"idle",
                "capabilities":{"accounts":true, "create":false, "management":false}
            }));
        }
    }
    if invalid {
        Err("WSL 入口登记不可用，请检查本机配置")
    } else {
        Ok(())
    }
}

enum Operation {
    List,
    Connect,
    Models {
        id: String,
        expected_revision: String,
        refresh: bool,
    },
    Checked {
        expected_revision: String,
        request: Checked,
    },
}

enum Checked {
    Local(Import),
    Remote(WslAccountChange),
}

fn parse_request(mut value: Value) -> Result<(WslProvider, Option<String>, Operation)> {
    let fields = value.as_object_mut().context("CLI 接入请求无效")?;
    ensure!(
        fields.remove("action").as_ref().and_then(Value::as_str) == Some("wslAccounts"),
        "CLI 操作无效"
    );
    let provider = serde_json::from_value(fields.remove("provider").context("WSL 客户端缺失")?)
        .context("WSL 客户端无效")?;
    if fields.get("operation").and_then(Value::as_str) == Some("environments") {
        ensure!(fields.len() == 1, "WSL 环境读取参数无效");
        return Ok((provider, None, Operation::List));
    }
    let entry = fields
        .remove("entry")
        .and_then(|v| v.as_str().map(String::from))
        .context("WSL 入口缺失")?;
    let operation = fields
        .get("operation")
        .and_then(Value::as_str)
        .context("WSL 操作缺失")?;
    if matches!(operation, "list" | "connect") {
        ensure!(fields.len() == 1, "WSL 读取参数无效");
        let operation = if operation == "connect" {
            Operation::Connect
        } else {
            Operation::List
        };
        return Ok((provider, Some(entry), operation));
    }
    if operation == "models" {
        ensure!(
            fields.keys().all(|key| matches!(
                key.as_str(),
                "operation" | "id" | "refresh" | "expectedRevision"
            )) && fields.get("refresh").is_none_or(Value::is_boolean),
            "WSL 模型请求无效"
        );
        let id = fields
            .remove("id")
            .and_then(|value| value.as_str().map(String::from))
            .context("WSL 模型账号缺失")?;
        let expected_revision = fields
            .remove("expectedRevision")
            .and_then(|value| value.as_str().map(String::from))
            .context("请刷新 WSL 账号后再操作")?;
        ensure!(
            expected_revision.len() == 64
                && expected_revision
                    .bytes()
                    .all(|byte| byte.is_ascii_hexdigit())
        );
        return Ok((
            provider,
            Some(entry),
            Operation::Models {
                id,
                expected_revision,
                refresh: fields
                    .get("refresh")
                    .and_then(Value::as_bool)
                    .unwrap_or(false),
            },
        ));
    }
    let importing = matches!(operation, "import-sources" | "import-api");
    let expected_revision = fields
        .remove("expectedRevision")
        .and_then(|v| v.as_str().map(String::from))
        .context("请刷新 WSL 账号后再操作")?;
    ensure!(
        expected_revision.len() == 64 && expected_revision.bytes().all(|b| b.is_ascii_hexdigit()),
        "WSL 账号版本无效"
    );
    let request = if importing {
        Checked::Local(serde_json::from_value(value).context("WSL 导入请求无效")?)
    } else {
        Checked::Remote(serde_json::from_value(value).context("WSL 账号操作无效")?)
    };
    Ok((
        provider,
        Some(entry),
        Operation::Checked {
            expected_revision,
            request,
        },
    ))
}

mod catalog;

fn check_profile(
    profiles: &ClientProfiles,
    provider: WslProvider,
    profile: &WslProfile,
    proof: &WslProfileProof,
) -> Result<()> {
    ensure!(
        profile.enabled && profiles.directory.wsl_profiles(provider)?.contains(profile),
        "WSL 登记身份已变化"
    );
    ensure!(
        proof.provider == provider
            && proof.directory == profile.config_dir
            && proof.user == profile.user,
        "WSL 账号结果与所选环境不一致"
    );
    profiles.check_wsl_mapping(&profile.distribution, &proof.windows_directory)
}

fn check_admission(
    snapshot: &bridge_transport::WslAccounts,
    change: &WslAccountChange,
) -> Result<()> {
    match change {
        WslAccountChange::Switch {
            id,
            expected_identity,
        } => {
            ensure!(
                snapshot.identity.as_ref() == Some(expected_identity),
                "WSL 原生配置已变化，请刷新后再操作"
            );
            if let Some(blocker) = snapshot.switch_blocker {
                anyhow::bail!("{}", blocker_message(blocker));
            }
            ensure!(
                !snapshot.restore_only || id == "native",
                "请先恢复原始 WSL 登录"
            );
            ensure!(
                snapshot.rows.iter().any(|row| match row {
                    WslAccountSummary::Native { active } => id == "native" && !active,
                    WslAccountSummary::Api {
                        id: saved, active, ..
                    } => id == saved && !active,
                }),
                "请选择可切换的 WSL 接入"
            );
        }
        WslAccountChange::ImportCurrent { expected_identity } => {
            ensure!(
                snapshot.identity.as_ref() == Some(expected_identity) && snapshot.can_capture,
                "WSL 当前登录已变化或由外部工具管理，请刷新后再操作"
            );
        }
        _ => ensure!(!snapshot.restore_only, "请先恢复原始 WSL 登录"),
    }
    Ok(())
}

fn blocker_message(reason: bridge_transport::WslSwitchBlocker) -> &'static str {
    use bridge_transport::WslSwitchBlocker::*;
    match reason {
        Managed => "此接入包含外部管理、配置 profile 或系统凭据，请使用 WSL 原工具管理",
        Changed => "原始 WSL 配置已被外部修改，请使用原工具处理",
        Running => "此 WSL 配置仍有客户端或共享服务运行，请先在原终端退出后切换",
        Override => "WSL 环境变量或 shell 配置包含认证覆盖，请使用原工具处理",
        Pending => "此 WSL 接入存在结果待核对的操作，请刷新后检查",
        Unknown => "无法核验 WSL 运行状态，暂不能切换账号",
    }
}

pub(super) async fn access(
    profiles: ClientProfiles,
    remote: &RemoteAccess,
    value: Value,
    gate: Arc<Mutex<()>>,
    sources: Sources,
) -> Result<Value> {
    let (provider, entry, operation) = parse_request(value)?;
    let connect = matches!(operation, Operation::Connect);
    let exclusive = connect || matches!(operation, Operation::Checked { .. });
    let _write = if exclusive {
        Some(gate.lock_owned().await)
    } else {
        None
    };
    let directory = profiles.directory.clone();
    let (rows, _lock) = tokio::task::spawn_blocking(move || -> Result<_> {
        let lock = if exclusive {
            Some(directory.lock()?)
        } else {
            None
        };
        Ok((directory.wsl_profiles(provider)?, lock))
    })
    .await??;
    let Some(entry) = entry else {
        let running = bridge_platform::running_distributions().await.ok();
        return crate::desktop::wsl_cli_environments_snapshot(provider, rows, running.as_deref());
    };
    let profile = rows
        .into_iter()
        .find(|row| row.id == entry)
        .context("WSL 入口未登记")?;
    ensure!(profile.enabled, "此 WSL 入口已关闭");
    if let Operation::Models {
        id,
        expected_revision,
        refresh,
    } = operation
    {
        return catalog::load(
            profiles,
            remote,
            provider,
            profile,
            id,
            expected_revision,
            refresh,
        )
        .await;
    }
    let operation = if let Operation::Checked {
        expected_revision,
        request,
    } = operation
    {
        let current = remote
            .wsl_profile(provider, &profile, WslProfileOperation::List, false)
            .await?
            .context("WSL 发行版未运行")?;
        let local = profiles.clone();
        let target = profile.clone();
        let prepared = tokio::task::spawn_blocking(move || {
            check_profile(&local, provider, &target, &current)?;
            let snapshot = current.accounts.as_ref().context("WSL 账号快照缺失")?;
            ensure!(
                snapshot.revision == expected_revision,
                "WSL 账号内容已变化，请刷新后再操作"
            );
            let prepared = match request {
                Checked::Local(import) => {
                    ensure!(!snapshot.restore_only, "请先恢复原始 WSL 登录");
                    sources.prepare(&local, provider, &target, &expected_revision, import)?
                }
                Checked::Remote(change) => {
                    check_admission(snapshot, &change)?;
                    if matches!(change, WslAccountChange::Switch { .. }) {
                        check_legacy_operations(&local, provider, &target)?;
                    }
                    Prepared::Change(change)
                }
            };
            Ok::<_, anyhow::Error>((expected_revision, prepared))
        })
        .await??;
        match prepared {
            (_, Prepared::List(value)) => return Ok(value),
            (expected_revision, Prepared::Change(change)) => WslProfileOperation::Change {
                expected_revision,
                change,
            },
        }
    } else {
        WslProfileOperation::List
    };
    let proof = remote
        .wsl_profile(provider, &profile, operation, connect)
        .await?;
    ensure!(!exclusive || proof.is_some(), "WSL 发行版未运行");
    tokio::task::spawn_blocking(move || {
        if let Some(result) = &proof {
            check_profile(&profiles, provider, &profile, result)?;
        }
        let legacy_ready = check_legacy_operations(&profiles, provider, &profile).is_ok();
        account_list(provider, &profile, proof, legacy_ready)
    })
    .await?
}

fn check_legacy_operations(
    profiles: &ClientProfiles,
    provider: WslProvider,
    profile: &WslProfile,
) -> Result<()> {
    if provider == WslProvider::Codex
        && let Some(legacy) = &profiles.legacy
    {
        profile.check_legacy_operations(legacy)?;
    }
    Ok(())
}

fn account_list(
    provider: WslProvider,
    profile: &WslProfile,
    proof: Option<WslProfileProof>,
    legacy_ready: bool,
) -> Result<Value> {
    let target = json!({"distribution":profile.distribution,"user":profile.user,"configDir":profile.config_dir});
    let Some(proof) = proof else {
        return Ok(json!({
            "provider":provider,"entry":profile.id,"available":false,"activeVerified":false,
            "identity":null,"target":target,"activeId":null,"accounts":[],"storeRevision":null,
            "capabilities":{"save":false,"capture":false,"import":false,"switch":false,"restore":false,"models":false,"connect":true}
        }));
    };
    let snapshot = proof.accounts.context("WSL 账号结果缺失")?;
    let valid_digest =
        |value: &str| value.len() == 64 && value.bytes().all(|b| b.is_ascii_hexdigit());
    ensure!(
        valid_digest(&snapshot.revision)
            && snapshot.identity.as_deref().is_none_or(valid_digest)
            && snapshot.catalog.is_none(),
        "WSL 账号版本无效"
    );
    let rows = snapshot.rows;
    ensure!(rows.len() <= 513, "WSL 账号数量无效");
    let mut ids = HashSet::new();
    let mut accounts = Vec::new();
    let mut active_id = None;
    for row in rows {
        let row = match row {
            WslAccountSummary::Native { active } => {
                json!({"id":"native", "kind":"native", "name":"原始 WSL 登录", "active":active})
            }
            WslAccountSummary::Api {
                id,
                name,
                model,
                base_url,
                auth_scheme,
                model_identity,
                active,
            } => {
                ensure!(
                    id.len() == 32
                        && id
                            .bytes()
                            .all(|b| b.is_ascii_hexdigit() && !b.is_ascii_uppercase()),
                    "WSL 接入标识无效"
                );
                for (text, max) in [(&name, 80), (&model, 200)] {
                    ensure!(
                        !text.trim().is_empty()
                            && text.chars().count() <= max
                            && !text.chars().any(char::is_control),
                        "WSL 接入信息无效"
                    );
                }
                ensure!(
                    base_url.as_ref().is_none_or(|url| url.len() <= 2000
                        && !url.contains(['?', '#', '@', '\\'])
                        && !url.chars().any(char::is_control)),
                    "WSL 接入地址无效"
                );
                ensure!(
                    matches!(auth_scheme.as_deref(), None | Some("bearer" | "x-api-key")),
                    "WSL 接入认证方式无效"
                );
                ensure!(valid_digest(&model_identity), "WSL 模型身份无效");
                json!({"id":id, "kind":"api", "name":name, "model":model, "active":active, "baseUrl":base_url,"authScheme":auth_scheme})
            }
        };
        ensure!(ids.insert(row["id"].clone()), "WSL 接入标识重复");
        if row["active"] == true {
            ensure!(active_id.is_none(), "WSL 当前接入不唯一");
            active_id = Some(row["id"].clone());
        }
        accounts.push(row);
    }
    let mut blockers = snapshot
        .switch_blocker
        .map(blocker_message)
        .into_iter()
        .collect::<Vec<_>>();
    if !legacy_ready {
        blockers.push("请先核对旧版 WSL 操作记录和共享服务恢复状态");
    }
    let ready = snapshot.identity.is_some() && blockers.is_empty();
    let has_native = accounts.iter().any(|row| row["kind"] == "native");
    let models_available = accounts
        .iter()
        .any(|row| row["kind"] == "api" && row["baseUrl"].is_string());
    Ok(json!({
        "provider":provider, "entry":profile.id, "available":true, "activeVerified":false,
        "identity":snapshot.identity, "blockers":blockers, "target":target,
        "activeId":active_id, "accounts":accounts, "storeRevision":snapshot.revision,
        "capabilities":{
            "save":!snapshot.restore_only, "capture":snapshot.can_capture, "import":!snapshot.restore_only,
            "switch":ready && !snapshot.restore_only, "restore":ready && has_native,
            "models":models_available, "connect":false
        }
    }))
}
