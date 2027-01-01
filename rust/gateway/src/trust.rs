use crate::creation::{CreationFactory, CreationSession};
use bridge_codex::app_server_stdio::StdioRequestError;
use bridge_platform::inspect_local_directory;
use serde_json::{Value, json};
use sha2::{Digest, Sha256};
use std::{path::Path, sync::Arc};
use subtle::ConstantTimeEq;

#[derive(Debug)]
pub(crate) enum TrustFailure {
    NotSent(String),
    Unknown(String),
    Conflict(String),
    Unavailable(String),
}

pub(crate) struct TrustProject<'a> {
    pub key: &'a str,
    pub cwd: &'a str,
    pub expected_identity: &'a str,
    pub confirmed: bool,
    pub confirmation: Option<&'a str>,
}

pub(crate) async fn trust_local_project(
    factory: &dyn CreationFactory,
    slots: &Arc<tokio::sync::Semaphore>,
    codex_home: std::path::PathBuf,
    project: TrustProject<'_>,
) -> Result<Value, TrustFailure> {
    let TrustProject {
        key,
        cwd,
        expected_identity,
        confirmed,
        confirmation,
    } = project;
    ensure_identity(cwd, expected_identity)?;
    let token = confirmation_token(key, cwd, expected_identity);
    if confirmed
        && !confirmation.is_some_and(|value| bool::from(value.as_bytes().ct_eq(token.as_bytes())))
    {
        return Err(TrustFailure::Conflict("所选项目已变化，请重新确认".into()));
    }
    let _slot = slots
        .clone()
        .try_acquire_owned()
        .map_err(|_| TrustFailure::Conflict("Codex 正在处理其他操作，请稍后再试".into()))?;
    let runtime = factory
        .select(codex_home.clone())
        .await
        .map_err(TrustFailure::Unavailable)?;
    let mut app = factory
        .launch(&runtime, &codex_home)
        .await
        .map_err(|error| match error {
            StdioRequestError::NotSent(message) => TrustFailure::NotSent(message),
            StdioRequestError::Unknown(message) => TrustFailure::Unknown(message),
        })?;

    let result = async {
        ensure_identity(cwd, expected_identity)?;
        let initial = read_project_config(app.as_mut(), cwd).await?;
        let trusted = is_trusted(&initial, cwd);
        if trusted || !confirmed {
            return Ok(trust_response(trusted, cwd, &token));
        }

        let version = active_user_layer_version(&initial)?;
        ensure_identity(cwd, expected_identity)?;
        let key_path = format!(
            "projects.{}.trust_level",
            serde_json::to_string(cwd).map_err(|error| {
                TrustFailure::Unavailable(format!("无法编码 Codex 项目路径：{error}"))
            })?
        );
        let write = app
            .request(
                "config/batchWrite",
                json!({"edits":[{
                    "keyPath":key_path,
                    "value":"trusted",
                    "mergeStrategy":"replace"
                }],"filePath":null,"expectedVersion":version,"reloadUserConfig":true}),
            )
            .await
            .map_err(|error| match error {
                StdioRequestError::NotSent(message) => TrustFailure::NotSent(message),
                StdioRequestError::Unknown(message) => TrustFailure::Unknown(format!(
                    "目录信任写入结果尚未确认；检查 Codex App 配置后再继续：{message}"
                )),
            })?;
        if write["status"] != "ok" {
            return Err(TrustFailure::Unknown(
                "目录信任写入结果尚未确认；检查 Codex App 配置后再继续".into(),
            ));
        }
        let confirmed_state = read_project_config(app.as_mut(), cwd).await.map_err(|_| {
            TrustFailure::Unknown("目录信任已提交，但回读结果尚未确认；不会自动重放".into())
        })?;
        if !is_trusted(&confirmed_state, cwd) {
            return Err(TrustFailure::Unknown(
                "目录信任已提交，但 Codex 未确认目标项目；不会自动重放".into(),
            ));
        }
        ensure_identity(cwd, expected_identity).map_err(|_| {
            TrustFailure::Unknown("目录信任已确认，但项目目录身份随后改变；不会继续创建".into())
        })?;
        Ok(trust_response(true, cwd, &token))
    }
    .await;
    let close = app.close().await;
    match result {
        Err(error) => Err(error),
        Ok(value) => {
            close.map_err(|error| {
                TrustFailure::Unavailable(format!(
                    "Codex 配置已回读，但短期连接未能正常关闭：{error:?}"
                ))
            })?;
            Ok(value)
        }
    }
}

async fn read_project_config(
    app: &mut dyn CreationSession,
    cwd: &str,
) -> Result<Value, TrustFailure> {
    app.request("config/read", json!({"cwd":cwd,"includeLayers":true}))
        .await
        .map_err(|error| match error {
            StdioRequestError::NotSent(message) => TrustFailure::NotSent(message),
            StdioRequestError::Unknown(message) => {
                TrustFailure::Unavailable(format!("无法读取 Codex 项目配置：{message}"))
            }
        })
}

fn active_user_layer_version(config: &Value) -> Result<&str, TrustFailure> {
    let layers = config["layers"].as_array().ok_or_else(|| {
        TrustFailure::Unavailable("无法确认 Codex 用户配置层，请在电脑 App 中信任此项目".into())
    })?;
    let mut candidates = layers.iter().filter(|layer| {
        layer["name"]["type"] == "user"
            && (layer["name"]["profile"].is_null()
                || layer["name"]["profile"] == false
                || layer["name"]["profile"] == "")
    });
    let Some(layer) = candidates.next() else {
        return Err(TrustFailure::Unavailable(
            "无法确认 Codex 用户配置层，请在电脑 App 中信任此项目".into(),
        ));
    };
    if candidates.next().is_some()
        || !(layer["disabledReason"].is_null() || layer["disabledReason"] == "")
    {
        return Err(TrustFailure::Unavailable(
            "Codex 用户配置层不唯一或不可写，请在电脑 App 中信任此项目".into(),
        ));
    }
    layer["version"]
        .as_str()
        .filter(|version| {
            !version.is_empty() && version.len() <= 512 && !version.chars().any(char::is_control)
        })
        .ok_or_else(|| {
            TrustFailure::Unavailable(
                "无法确认 Codex 用户配置版本，请在电脑 App 中信任此项目".into(),
            )
        })
}

fn ensure_identity(cwd: &str, expected_identity: &str) -> Result<(), TrustFailure> {
    let identity = inspect_local_directory(Path::new(cwd))
        .map_err(|error| TrustFailure::Conflict(format!("项目目录不可用或已变化：{error}")))?;
    if identity.object_id != expected_identity {
        return Err(TrustFailure::Conflict(
            "项目目录对象已变化，请重新选择目录".into(),
        ));
    }
    Ok(())
}

fn is_trusted(config: &Value, cwd: &str) -> bool {
    config["config"]["projects"][cwd]["trust_level"] == "trusted"
}

fn trust_response(trusted: bool, cwd: &str, confirmation: &str) -> Value {
    json!({"trusted":trusted,"required":!trusted,"path":cwd,"confirmation":confirmation,
        "environment":"此电脑 · Codex App"})
}

fn confirmation_token(key: &str, cwd: &str, object_id: &str) -> String {
    let mut digest = Sha256::new();
    digest.update(b"cmb-codex-project-trust-v1\0");
    digest.update(key.as_bytes());
    digest.update([0]);
    digest.update(cwd.as_bytes());
    digest.update([0]);
    digest.update(object_id.as_bytes());
    hex::encode(digest.finalize())
}
