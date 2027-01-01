//! A live Codex connection may already be shared by other viewers. Only the
//! login that explicitly joined this CLI may authorize its own sample.
use super::{
    Gateway, Shared, codex_enabled, error,
    prediction::{Options, Samples},
};
use axum::{
    Json,
    extract::{Path, Query, State},
    http::{HeaderMap, StatusCode},
    response::Response,
};
use bridge_codex::{
    LiveCodexThread,
    live::prediction::{NativeConfig, Settings, Target},
};
use serde::Deserialize;
use serde_json::{Value, json};
use sha2::{Digest, Sha256};
use std::{
    collections::VecDeque,
    sync::{Arc, Mutex, Weak},
    time::Duration,
};
use uuid::Uuid;

struct Binding {
    id: Uuid,
    login: String,
    live: Weak<LiveCodexThread>,
    account: String,
}

#[derive(Default)]
pub(crate) struct Predictions {
    joined: Mutex<VecDeque<Binding>>,
    samples: Samples,
    config: NativeConfig,
}

pub(super) async fn attach(service: &Gateway, headers: &HeaderMap, live: &Arc<LiveCodexThread>) {
    if !service.local_management || !codex_enabled(service) {
        return;
    }
    let Some(login) = service.auth.session_owner(headers) else {
        return;
    };
    // An optional capability cannot make a successful resume fail.
    let Ok(Ok(account)) = tokio::time::timeout(Duration::from_secs(3), live.joined_account()).await
    else {
        return;
    };
    let mut joined = service.codex_predictions.joined.lock().unwrap();
    let connection = Arc::downgrade(live);
    joined.retain(|row| row.live.strong_count() > 0);
    if joined
        .iter()
        .any(|row| row.login == login && row.live.ptr_eq(&connection) && row.account == account)
    {
        return;
    }
    joined.retain(|row| row.login != login || !row.live.ptr_eq(&connection));
    joined.push_front(Binding {
        id: Uuid::new_v4(),
        login,
        live: connection,
        account,
    });
    joined.truncate(128);
}

fn scope(binding: Uuid, target: &Target) -> [u8; 32] {
    Sha256::new()
        .chain_update(binding.as_bytes())
        .chain_update(target.revision)
        .finalize()
        .into()
}

impl Predictions {
    pub(crate) fn clear(&self) {
        self.joined.lock().unwrap().clear();
    }

    pub(super) fn binding(
        &self,
        login: &str,
        live: &Arc<LiveCodexThread>,
    ) -> Option<(Uuid, String)> {
        let connection = Arc::downgrade(live);
        self.joined
            .lock()
            .unwrap()
            .iter()
            .find(|row| row.login == login && row.live.ptr_eq(&connection))
            .map(|row| (row.id, row.account.clone()))
    }

    pub(super) async fn decorate(
        &self,
        login: &str,
        live: &Arc<LiveCodexThread>,
        idle: bool,
        meta: &mut Value,
    ) {
        let Some((binding, account)) = self.binding(login, live) else {
            return;
        };
        let Ok((current, target)) = live.prediction_view(idle).await else {
            return;
        };
        if current != account {
            return;
        }
        meta["draftAccountIdentity"] = json!(account);
        let Some(target) = target else { return };
        let key = scope(binding, &target);
        meta["composerPrediction"] = json!({"id":hex::encode(&key[..12]),
            "sourceTurnId":target.turn,"status":"available","options":1});
    }
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub(super) struct Local {
    host: Option<String>,
    entry: Option<String>,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub(super) struct Request {
    source_turn_id: String,
    prediction_id: String,
    generate: bool,
    options: Options,
}

fn changed() -> Response {
    error(
        StatusCode::CONFLICT,
        "账号、会话或回合已变化，请重新打开建议设置",
    )
}

pub(super) async fn generate(
    State(service): State<Shared>,
    Path(id): Path<Uuid>,
    Query(local): Query<Local>,
    headers: HeaderMap,
    Json(input): Json<Request>,
) -> Result<Json<Value>, Response> {
    if !service.local_management || !codex_enabled(&service) {
        return Err(error(StatusCode::FORBIDDEN, "当前接入不支持输入建议"));
    }
    if !matches!(local.host.as_deref(), None | Some("local"))
        || !matches!(local.entry.as_deref(), None | Some("desktop"))
        || id.is_nil()
        || !input.generate
        || input.prediction_id.len() != 24
        || !(1..=128).contains(&input.source_turn_id.len())
    {
        return Err(error(StatusCode::BAD_REQUEST, "输入建议请求无效"));
    }
    let login = service.auth.session_owner(&headers).ok_or_else(changed)?;
    // Keep the reservation until the native result, even after HTTP cancellation.
    tokio::spawn(sample(service, login, id, input))
        .await
        .map_err(|_| changed())?
}

async fn sample(
    service: Shared,
    login: String,
    id: Uuid,
    input: Request,
) -> Result<Json<Value>, Response> {
    let predictions = &service.codex_predictions;
    let live = service
        .live_sessions
        .read()
        .await
        .get(&id)
        .cloned()
        .ok_or_else(changed)?;
    let binding = predictions.binding(&login, &live).ok_or_else(changed)?;
    let account = match &input.options {
        Options::Native { account } | Options::Custom { account, .. } => account,
    };
    if *account != binding.1 {
        return Err(changed());
    }
    let target = live.prediction_target().await.map_err(|_| changed())?;
    let key = scope(binding.0, &target);
    let authorized = || {
        service.auth.active_owner(&login)
            && codex_enabled(&service)
            && !service.shutdown.is_cancelled()
            && predictions.binding(&login, &live).as_ref() == Some(&binding)
            && service.live_sessions.try_read().is_ok_and(|sessions| {
                sessions
                    .get(&id)
                    .is_some_and(|entry| Arc::ptr_eq(entry, &live))
            })
    };
    if !authorized()
        || *account != target.account
        || input.source_turn_id != target.turn
        || input.prediction_id != hex::encode(&key[..12])
    {
        return Err(changed());
    }
    let _claim = predictions
        .samples
        .claim(key)
        .ok_or_else(|| error(StatusCode::CONFLICT, "正在生成输入建议…"))?;
    let options = Sha256::digest(serde_json::to_vec(&input.options).unwrap()).into();
    if let Some(text) = predictions.samples.lookup(key, options) {
        return Ok(Json(json!({"text":text})));
    }
    let settings = match input.options {
        Options::Native { .. } => {
            predictions
                .config
                .settings(&live, &target)
                .await
                .map_err(|_| {
                    error(
                        StatusCode::BAD_REQUEST,
                        "当前账号或模型未启用原生建议，可改用自定义",
                    )
                })?
        }
        Options::Custom {
            model,
            effort,
            prompt,
            ..
        } => Settings::custom(&prompt, model, effort)
            .map_err(|_| error(StatusCode::BAD_REQUEST, "输入建议设置无效"))?,
    };
    let result = live
        .sample_draft(&target, settings, authorized)
        .await
        .map_err(|_| {
            error(
                StatusCode::CONFLICT,
                "暂时无法生成输入建议，请确认账号、模型和最新回合",
            )
        })?;
    if !authorized() {
        return Err(changed());
    }
    if let Some(text) = result {
        predictions.samples.remember(key, options, &text);
        Ok(Json(json!({"text":text})))
    } else {
        Ok(Json(json!({})))
    }
}
