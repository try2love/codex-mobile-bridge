use super::Console;
use anyhow::{Context, Result, ensure};
use bridge_providers::antigravity::{NativeSession, Store};
use serde::Deserialize;
use serde_json::{Value, json};
use uuid::Uuid;

#[derive(Deserialize)]
#[serde(deny_unknown_fields, tag = "action", rename_all = "camelCase")]
enum PanelRequest {
    Accounts {
        operation: String,
    },
    Account {
        #[serde(default)]
        refresh: bool,
    },
}

pub(super) async fn accounts(console: &Console, mut value: Value) -> Result<Value> {
    let fields = value.as_object_mut().context("账号请求无效")?;
    ensure!(
        fields.remove("provider") == Some(json!("antigravity"))
            && fields
                .remove("entry")
                .is_none_or(|entry| entry == "antigravity"),
        "账号来源无效"
    );
    let models = match serde_json::from_value(value).context("账号请求无效")? {
        PanelRequest::Accounts { operation } => {
            ensure!(operation == "list", "仅支持查看当前账号");
            None
        }
        PanelRequest::Account { refresh } => Some(refresh),
    };
    let permit = console
        .status_reads
        .clone()
        .try_acquire_owned()
        .context("本机读取请求过多，请稍后重试")?;
    let store = Store::new(console.default_home.parent().context("无法确定用户目录")?);
    let mut sources = console.antigravity_accounts.clone().lock_owned().await;
    // Native discovery and directory checks are blocking. Keep them off the
    // command executor while allowing the three independent RPCs to overlap.
    tokio::task::spawn_blocking(move || {
        let _permit = permit;
        sources.desktop(&store, models)
    })
    .await
    .context("读取 Antigravity 账号失败")?
}

#[derive(Deserialize)]
#[serde(
    deny_unknown_fields,
    tag = "operation",
    rename_all = "camelCase",
    rename_all_fields = "camelCase"
)]
enum Request {
    List {},
    Catalog {
        session_id: String,
        surface: String,
        #[serde(default, rename = "refresh")]
        _refresh: bool,
    },
    Settings {
        id: Uuid,
        session_id: String,
        surface: String,
        model_catalog_identity: String,
        model: String,
        #[serde(default)]
        effort: String,
    },
}

async fn discover(store: &Store, session_id: &str, surface: String) -> Result<NativeSession> {
    let store = store.clone();
    let session_id = session_id.to_owned();
    tokio::task::spawn_blocking(move || store.native_session(&session_id, Some(&surface)))
        .await
        .context("核验 Antigravity 失败")?
        .map_err(|_| anyhow::anyhow!("无法核验聊天来源，请重新加载聊天与模型"))
}

pub(super) async fn management(console: &Console, mut value: Value) -> Result<Value> {
    let request = value.as_object_mut().context("Antigravity 管理请求无效")?;
    ensure!(
        request.remove("action").as_ref().and_then(Value::as_str) == Some("antigravity-management")
    );
    let store = Store::new(console.default_home.parent().context("无法确定用户目录")?);
    let journal = console.receipts.clone();
    let request: Request =
        serde_json::from_value(value).map_err(|_| anyhow::anyhow!("Antigravity 管理请求无效"))?;
    let unavailable = |_| anyhow::anyhow!("无法读取当前来源的模型，请重新加载聊天与模型");
    match request {
        Request::List {} => tokio::task::spawn_blocking(move || store.management())
            .await
            .context("读取 Antigravity 失败")?
            .map_err(|_| anyhow::anyhow!("暂时无法读取 Antigravity 本机历史")),
        Request::Catalog {
            session_id,
            surface,
            ..
        } => {
            let session = discover(&store, &session_id, surface).await?;
            let mut catalog = session.catalog().await.map_err(unavailable)?;
            tokio::task::spawn_blocking(move || {
                let account = catalog["cache"]["identity"]
                    .as_str()
                    .context("原生账号不可用")?;
                if let Some(saved) = journal.antigravity_model(account, &session_id)? {
                    catalog["currentModel"] = json!(saved.model);
                    catalog["currentEffort"] = json!(saved.effort);
                }
                session.recheck(&store)?;
                catalog["capabilities"]["localModelSettings"] = json!(session.controllable());
                Ok::<_, anyhow::Error>(catalog)
            })
            .await
            .context("核验 Antigravity 失败")?
            .map_err(unavailable)
        }
        Request::Settings {
            id,
            session_id,
            surface,
            model_catalog_identity,
            model,
            effort,
        } => {
            ensure!(!id.is_nil(), "配置请求无效");
            let write = console.acquire_write_gate().await;
            let session = discover(&store, &session_id, surface).await?;
            let selected = session
                .resolve_model(&model_catalog_identity, &model, &effort)
                .await
                .map_err(|_| anyhow::anyhow!("账号或模型已变化，请重新加载聊天与模型"))?;
            tokio::task::spawn_blocking(move || {
                let _write = write;
                session.recheck(&store)?;
                journal.save_antigravity_model(id, &model_catalog_identity, &session_id, &selected)
            })
            .await
            .context("保存 Antigravity 失败")?
            .map_err(|_| anyhow::anyhow!("无法保存，请重新加载聊天与模型"))?;
            Ok(json!({"status":"accepted","id":id,"model":model,"effort":effort}))
        }
    }
}
