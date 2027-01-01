//! A manual sample consumes quota. Bind it to one attached login and one
//! native projection. Never put the dialogue or resulting draft in a receipt.
use super::*;
use crate::api::prediction::Options;

type Key = [u8; 32];

#[derive(Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub(super) struct Request {
    session_id: String,
    source_turn_id: String,
    prediction_id: String,
    generate: bool,
    options: Options,
}

fn key(login: &str, generation: Uuid, binding: Uuid, state: &ControlState) -> Option<Key> {
    let source = state.prediction_key()?;
    Some(Sha256::digest(serde_json::to_vec(&(login, generation, binding, source)).ok()?).into())
}

pub(super) fn hint(
    login: &str,
    generation: Uuid,
    binding: Uuid,
    state: &ControlState,
) -> Option<Value> {
    let scope = key(login, generation, binding, state)?;
    Some(
        json!({"sourceTurnId":hex::encode(&scope[..16]),"id":hex::encode(&scope[16..28]),
        "status":"available","options":1}),
    )
}

pub(super) async fn generate(
    State(service): State<Shared>,
    headers: HeaderMap,
    RawQuery(query): RawQuery,
    Json(input): Json<Request>,
) -> Result<Json<Value>, Response> {
    let invalid = || error(StatusCode::BAD_REQUEST, "输入建议设置无效");
    if !input.generate
        || query.is_some()
        || !valid_id(&input.session_id)
        || input.source_turn_id.len() != 32
        || input.prediction_id.len() != 24
    {
        return Err(invalid());
    }
    let login = service.auth.session_owner(&headers).ok_or_else(disabled)?;
    let generation = service
        .deepseek
        .current()
        .filter(|_| service.local_management)
        .ok_or_else(disabled)?
        .generation;
    // A browser disconnect must not release the reservation while the plugin
    // is still sampling. The result is retained only if the login still owns it.
    tokio::spawn(sample(service, headers, input, login, generation))
        .await
        .map_err(|_| changed())?
}

async fn sample(
    service: Shared,
    headers: HeaderMap,
    input: Request,
    login: String,
    generation: Uuid,
) -> Result<Json<Value>, Response> {
    let invalid = || error(StatusCode::BAD_REQUEST, "输入建议设置无效");
    let controls = &service.deepseek_controls;
    let expected = controls
        .attached(&login, generation, &input.session_id)
        .ok_or_else(changed)?;
    let samples = controls.samples.try_read().map_err(|_| changed())?;
    let selection = controls.selection.read().await;
    let session = &input.session_id;
    let started = Instant::now();
    let (plugin, state) = service
        .deepseek
        .read_waiting(generation, observe(session))
        .await
        .map_err(|_| changed())?;
    let binding = controls
        .binding(&login, generation, session, &state, started)
        .filter(|binding| *binding == expected)
        .ok_or_else(changed)?;
    let scope = key(&login, generation, binding, &state).ok_or_else(changed)?;
    let authorized = || {
        service.deepseek.active(generation)
            && service.auth.session_owner(&headers).as_ref() == Some(&login)
            && controls.binding(&login, generation, session, &state, started) == Some(binding)
    };
    let (account, model, effort, prompt) = match &input.options {
        Options::Native { account } => (account, "", "", ""),
        Options::Custom {
            account,
            model,
            effort,
            prompt,
        } => (account, model.as_str(), effort.as_str(), prompt.as_str()),
    };
    if !authorized()
        || *account != hex::encode(state.account_scope)
        || input.source_turn_id != hex::encode(&scope[..16])
        || input.prediction_id != hex::encode(&scope[16..28])
    {
        return Err(changed());
    }
    let _claim = samples
        .claim(scope)
        .ok_or_else(|| error(StatusCode::CONFLICT, "正在生成输入建议…"))?;
    let options: Key = Sha256::digest(serde_json::to_vec(&input.options).unwrap()).into();
    if let Some(text) = samples.lookup(scope, options) {
        return Ok(Json(json!({"text":text})));
    }
    let prepared = tokio::time::timeout(
        Duration::from_secs(5),
        state.prepare_prediction(&plugin, model, effort, prompt),
    )
    .await
    .map_err(|_| changed())?
    .map_err(|_| invalid())?;
    if !authorized() {
        return Err(changed());
    }
    drop(selection);
    let result = prepared
        .dispatch()
        .await
        .map_err(|_| error(StatusCode::SERVICE_UNAVAILABLE, "暂时无法生成输入建议"))?;
    let (_, after) = service
        .deepseek
        .read_waiting(generation, observe(session))
        .await
        .map_err(|_| changed())?;
    if !authorized() || key(&login, generation, binding, &after) != Some(scope) {
        return Err(changed());
    }
    match result {
        Some(text) => {
            samples.remember(scope, options, &text);
            Ok(Json(json!({"text":text})))
        }
        None => Ok(Json(json!({}))),
    }
}
