//! Gateway-wide settings. The account identity and personal quota are not inputs to public feeds.
use super::{AccountsQuery, Shared, current, error};
use crate::notifications::{self, unix_seconds};
use axum::{
    Json,
    extract::{Query, RawQuery, State},
    http::StatusCode,
    response::{IntoResponse, Response},
};
use bridge_providers::reset_outlook::{Check, Feed, Source};
use bridge_storage::{Directory, ResetSettings, ResetWatch};
use serde::Deserialize;
use serde_json::{Value, json};
use std::{sync::atomic::Ordering, time::Duration};

pub(crate) struct Outlook {
    settings: Option<ResetSettings>,
    codex: Feed,
    gemini: Feed,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct Toggle {
    enabled: bool,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields, rename_all = "camelCase")]
struct Preferences {
    global_reset: bool,
    #[serde(default)]
    global_reset_signal: Option<bool>,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct Reminders {
    preferences: Preferences,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields, rename_all = "lowercase")]
pub(crate) enum Change {
    Enabled(bool),
    Reminder(bool),
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct GeminiQuery {
    check: Option<String>,
}

fn invalid() -> Response {
    error(StatusCode::BAD_REQUEST, "重置动态设置无效")
}
fn unavailable() -> Response {
    error(
        StatusCode::SERVICE_UNAVAILABLE,
        "无法读取或保存重置动态设置",
    )
}

impl Outlook {
    pub(crate) fn open(directory: &Directory) -> Self {
        Self {
            settings: directory.reset_settings().ok(),
            codex: Feed::new(Source::Codex),
            gemini: Feed::new(Source::Gemini),
        }
    }

    pub(super) fn project(&mut self, snapshot: &mut Value, check: Option<Check>) {
        let Some(settings) = self.settings else {
            return;
        };
        snapshot["resetDynamicEnabled"] = json!(settings.codex.enabled);
        snapshot["geminiResetEnabled"] = json!(settings.gemini.enabled);
        snapshot["globalReset"] = if settings.codex.enabled {
            self.codex.snapshot(check)
        } else {
            Value::Null
        };
        snapshot["reminders"] = json!({"globalReset":settings.codex.reminder, "globalResetSignal":settings.codex.reminder});
    }

    fn gemini_status(&mut self, check: Option<Check>) -> Result<Value, Response> {
        let watch = self.settings.ok_or_else(unavailable)?.gemini;
        if !watch.enabled {
            return Ok(json!({"enabled":false}));
        }
        let mut value = self.gemini.snapshot(check);
        value["enabled"] = json!(true);
        value["reminder"] = json!(watch.reminder);
        Ok(value)
    }

    fn apply(
        &mut self,
        directory: &Directory,
        source: Source,
        change: Change,
    ) -> Result<(), Response> {
        let mut settings = self.settings.ok_or_else(unavailable)?;
        let watch = match source {
            Source::Codex => &mut settings.codex,
            Source::Gemini => &mut settings.gemini,
        };
        match change {
            Change::Enabled(enabled) => {
                if enabled && !watch.enabled {
                    watch.since = unix_seconds();
                }
                watch.enabled = enabled;
            }
            Change::Reminder(enabled) => {
                if !watch.enabled {
                    return Err(invalid());
                }
                if enabled && !watch.reminder {
                    watch.since = unix_seconds();
                }
                watch.reminder = enabled;
            }
        }
        if self.settings != Some(settings) {
            directory
                .save_reset_settings(settings)
                .map_err(|_| unavailable())?;
            self.settings = Some(settings);
        }
        Ok(())
    }
}

async fn update(service: &Shared, source: Source, change: Change) -> Result<(), Response> {
    let directory = service.directory.clone();
    let mut state = service.outlook.clone().lock_owned().await;
    // A disconnected browser must not interrupt publication after the atomic file replace.
    tokio::task::spawn_blocking(move || state.apply(&directory, source, change))
        .await
        .map_err(|_| unavailable())?
}

async fn codex_change(
    service: Shared,
    query: AccountsQuery,
    change: Change,
) -> Result<Json<Value>, Response> {
    if query.reset_forecast.is_some() {
        return Err(invalid());
    }
    let mut snapshot = current(&service, query).await?;
    update(&service, Source::Codex, change).await?;
    service.outlook.lock().await.project(&mut snapshot, None);
    Ok(Json(snapshot))
}

pub(crate) async fn toggle(
    State(service): State<Shared>,
    Query(query): Query<AccountsQuery>,
    Json(input): Json<Toggle>,
) -> Result<Json<Value>, Response> {
    codex_change(service, query, Change::Enabled(input.enabled)).await
}

pub(crate) async fn reminders(
    State(service): State<Shared>,
    Query(query): Query<AccountsQuery>,
    Json(input): Json<Reminders>,
) -> Result<Json<Value>, Response> {
    let p = input.preferences;
    if p.global_reset_signal.is_some_and(|v| v != p.global_reset) {
        return Err(invalid());
    }
    codex_change(service, query, Change::Reminder(p.global_reset)).await
}

pub(crate) async fn gemini(
    State(service): State<Shared>,
    Query(query): Query<GeminiQuery>,
) -> Response {
    let check = match query.check.as_deref() {
        None => None,
        Some("open") => Some(Check::Open),
        Some("refresh") => Some(Check::Refresh),
        _ => return invalid(),
    };
    service
        .outlook
        .lock()
        .await
        .gemini_status(check)
        .map(Json)
        .into_response()
}

pub(crate) async fn configure_gemini(
    State(service): State<Shared>,
    RawQuery(query): RawQuery,
    Json(input): Json<Change>,
) -> Result<Json<Value>, Response> {
    if query.is_some() {
        return Err(invalid());
    }
    update(&service, Source::Gemini, input).await?;
    service.outlook.lock().await.gemini_status(None).map(Json)
}

pub(crate) const HOST: &str = "account-reset";

pub(crate) struct Notice {
    pub kind: &'static str,
    pub id: String,
    pub title: &'static str,
    pub body: String,
}

fn notices(watch: ResetWatch, source: Source, value: &Value) -> Vec<Notice> {
    let mut events = Vec::new();
    if !watch.enabled || !watch.reminder || value["state"] != "ready" || value["stale"] != false {
        return events;
    }
    let mut add = |time: &Value, kind, title, body: &str| {
        if let Some(at) = time
            .as_f64()
            .filter(|t| *t > watch.since && *t <= unix_seconds())
        {
            events.push(Notice {
                kind,
                title,
                id: at.to_string(),
                body: format!("{body}\n{}", value["source"].as_str().unwrap_or_default()),
            });
        }
    };
    match source {
        Source::Codex => {
            add(
                &value["lastResetAt"],
                "globalReset",
                "Codex 重置动态",
                "第三方来源报告了全局重置。个人剩余额度请查看账号卡片。",
            );
            add(
                &value["officialSignal"]["at"],
                "globalResetSignal",
                "Codex 重置预告动态",
                "第三方来源收录了重置预告，尚未确认完成。",
            );
        }
        Source::Gemini => {
            let item = &value["announcement"];
            let audience = match item["scope"].as_str() {
                Some("all") => "所有方案",
                Some("paid") => "付费方案",
                _ => "范围见原帖",
            };
            let review = if item["provisional"] == true {
                "，待核实"
            } else {
                ""
            };
            add(
                &item["at"],
                "geminiReset",
                "Gemini 重置动态",
                &format!(
                    "Gemini Resets 收录了新公告（{audience}{review}）。个人额度请查看账号卡片。"
                ),
            );
        }
    }
    events
}

pub(crate) async fn pending(service: &Shared, check: Option<Check>) -> Vec<Notice> {
    let mut state = service.outlook.lock().await;
    let mut events = Vec::new();
    if let Some(settings) = state.settings {
        if service.codex_enabled.load(Ordering::Acquire)
            && settings.codex.enabled
            && settings.codex.reminder
        {
            events.extend(notices(
                settings.codex,
                Source::Codex,
                &state.codex.snapshot(check),
            ));
        }
        if settings.gemini.enabled && settings.gemini.reminder {
            events.extend(notices(
                settings.gemini,
                Source::Gemini,
                &state.gemini.snapshot(check),
            ));
        }
    }
    events
}

pub(crate) async fn worker(service: Shared) {
    let mut timer = tokio::time::interval(Duration::from_secs(30));
    timer.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Skip);
    loop {
        tokio::select! {
            _ = service.shutdown.cancelled() => return,
            _ = timer.tick() => {
                for event in pending(&service,Some(Check::Open)).await {
                    notifications::queue_reset(&service, event).await;
                }
            }
        }
    }
}
