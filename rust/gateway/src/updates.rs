use crate::{api::pins::Provider, auth::RequestClient, server::Gateway};
use axum::{
    Json,
    extract::{
        Extension, FromRequestParts, Request, State, WebSocketUpgrade,
        ws::{CloseFrame, Message},
    },
    http::{HeaderMap, Method, StatusCode, Uri, header},
    response::{IntoResponse, Response, Sse, sse::Event},
};
use bridge_codex::Codex;
use bridge_providers::ClaudeCliStore;
use serde::Deserialize;
use serde_json::json;
use std::{
    collections::{HashMap, HashSet},
    convert::Infallible,
    sync::{Arc, Mutex},
    time::Duration,
};
use subtle::ConstantTimeEq;
use tokio::sync::{Semaphore, broadcast, mpsc, watch};
use tokio::time::{Instant, timeout};
use tokio_util::sync::CancellationToken;
use uuid::Uuid;

mod harness;

const PROTOCOL: &str = "bridge.updates.v1";

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Subscription {
    specs: Vec<Spec>,
}

#[derive(Deserialize)]
#[serde(tag = "kind", rename_all = "lowercase", deny_unknown_fields)]
enum Spec {
    Clients {},
    #[serde(rename = "display-preferences")]
    DisplayPreferences {},
    Activity {
        hosts: crate::api::activity::ActivityHosts,
    },
    List {
        provider: String,
        entry: String,
    },
    Session {
        provider: String,
        entry: String,
        host: String,
        id: String,
    },
    Terminal {
        provider: String,
        entry: String,
        host: String,
        id: Uuid,
        terminal: Uuid,
        mode: String,
    },
    Agents {
        provider: String,
        entry: String,
        host: String,
        id: String,
    },
}

#[derive(Clone, Debug, Hash, Eq, PartialEq)]
enum Key {
    Clients,
    DisplayPreferences,
    List,
    Activity(Arc<[Uuid]>),
    Session(Uuid),
    Terminal {
        host: String,
        thread: Uuid,
        id: Uuid,
        pty: bool,
    },
    ClaudeList,
    ClaudeSession(Uuid),
    DeepseekList(Uuid),
    DeepseekSession {
        generation: Uuid,
        id: String,
    },
    ZcodeList,
    ZcodeSession(String),
    AntigravityList,
    AntigravitySession(String),
    AntigravityAgents(String),
}

impl Subscription {
    fn keys(self, service: &Gateway) -> Option<Vec<Key>> {
        if !(1..=16).contains(&self.specs.len()) {
            return None;
        }
        self.specs
            .into_iter()
            .map(|spec| match spec {
                Spec::Clients {} => Some(Key::Clients),
                Spec::DisplayPreferences {} => Some(Key::DisplayPreferences),
                Spec::Terminal {
                    provider,
                    entry,
                    host,
                    id,
                    terminal,
                    mode,
                } if crate::workspace::local_access(service)
                    && provider == "codex"
                    && entry.is_empty()
                    && (host == "local"
                        || cfg!(target_os = "linux")
                            && !host.is_empty()
                            && host.len() <= 256
                            && !host.starts_with("wsl:")
                            && !host.chars().any(char::is_control))
                    && !id.is_nil()
                    && !terminal.is_nil()
                    && matches!(mode.as_str(), "command" | "pty") =>
                {
                    Some(Key::Terminal {
                        host,
                        thread: id,
                        id: terminal,
                        pty: mode == "pty",
                    })
                }
                Spec::Activity { hosts } => {
                    let mut ids = hosts.validated()?;
                    ids.sort_unstable();
                    (!ids.is_empty()).then(|| Key::Activity(ids.into()))
                }
                Spec::List { provider, entry }
                    if provider == "codex" && matches!(entry.as_str(), "" | "desktop") =>
                {
                    Some(Key::List)
                }
                Spec::List { provider, entry }
                    if provider == "zcode"
                        && entry.is_empty()
                        && service.zcode.current().is_some() =>
                {
                    Some(Key::ZcodeList)
                }
                Spec::List { provider, entry }
                    if provider == "antigravity"
                        && entry.is_empty()
                        && service.antigravity.current().is_some() =>
                {
                    Some(Key::AntigravityList)
                }
                Spec::List { provider, entry } if provider == "deepseek" && entry.is_empty() => {
                    Some(Key::DeepseekList(service.deepseek.current()?.generation))
                }
                Spec::List { provider, entry } if provider == "claude" && entry.is_empty() => {
                    Some(Key::ClaudeList)
                }
                Spec::Agents {
                    provider,
                    entry,
                    host,
                    id,
                } if provider == "antigravity"
                    && entry.is_empty()
                    && host == "local"
                    && service.antigravity.current().is_some()
                    && crate::api::antigravity::valid_id(&id) =>
                {
                    Some(Key::AntigravityAgents(id))
                }
                Spec::Session {
                    provider,
                    entry,
                    host,
                    id,
                } if entry.is_empty() && host == "local" => match provider.as_str() {
                    "codex" => Uuid::parse_str(&id)
                        .ok()
                        .filter(|id| !id.is_nil())
                        .map(Key::Session),
                    "claude" => service.claude.session_uuid(&id).map(Key::ClaudeSession),
                    "deepseek" if crate::api::deepseek::valid_id(&id) => {
                        Some(Key::DeepseekSession {
                            generation: service.deepseek.current()?.generation,
                            id,
                        })
                    }
                    "antigravity"
                        if service.antigravity.current().is_some()
                            && crate::api::antigravity::valid_id(&id) =>
                    {
                        Some(Key::AntigravitySession(id))
                    }
                    "zcode"
                        if service.zcode.current().is_some()
                            && crate::api::zcode::valid_id(&id) =>
                    {
                        Some(Key::ZcodeSession(id))
                    }
                    _ => None,
                },
                _ => None,
            })
            .collect()
    }
}

type Versions = HashMap<Key, Option<u64>>;

#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) enum Invalidation {
    List(Provider),
    Session(Uuid),
    Claude { id: Uuid, login: String },
    Deepseek { generation: Uuid, id: String },
}

pub struct Updates {
    slots: Arc<Semaphore>,
    watched: Mutex<HashMap<Uuid, Vec<Key>>>,
    versions: watch::Sender<Arc<Versions>>,
    live_invalidations: broadcast::Sender<Invalidation>,
    harness: harness::Listeners,
}

impl Updates {
    pub fn new(
        codex: Arc<Codex>,
        claude: Arc<ClaudeCliStore>,
        zcode: Arc<crate::api::zcode::History>,
        antigravity: Arc<crate::api::antigravity::History>,
        deepseek: Arc<crate::api::deepseek::History>,
        shutdown: CancellationToken,
        display_revision: u64,
    ) -> Arc<Self> {
        let (live_invalidations, _) = broadcast::channel(64);
        let initial = Versions::from([
            (Key::Clients, Some(0)),
            (Key::DisplayPreferences, Some(display_revision)),
        ]);
        let hub = Arc::new(Self {
            slots: Arc::new(Semaphore::new(32)),
            watched: Mutex::default(),
            versions: watch::channel(Arc::new(initial)).0,
            live_invalidations,
            harness: harness::Listeners::default(),
        });
        let weak = Arc::downgrade(&hub);
        tokio::spawn(shutdown.run_until_cancelled_owned(async move {
            while let Some(hub) = weak.upgrade() {
                let keys: HashSet<_> = hub
                    .watched
                    .lock()
                    .unwrap()
                    .values()
                    .flatten()
                    .cloned()
                    .collect();
                let mut values = Versions::new();
                if keys
                    .iter()
                    .any(|key| matches!(key, Key::List | Key::Session(_) | Key::Activity(_)))
                {
                    let threads = keys
                        .iter()
                        .filter_map(|key| {
                            if let Key::Session(id) = key {
                                Some(*id)
                            } else {
                                None
                            }
                        })
                        .collect::<Vec<_>>();
                    let stamps = codex.revisions(threads.clone()).await.unwrap_or_default();
                    let list = stamps.first().copied().flatten();
                    values.insert(Key::List, list);
                    // Sidebar groups track the index and their live owners, not 500 rollout files.
                    for key in keys.iter().filter(|key| matches!(key, Key::Activity(_))) {
                        values.insert(key.clone(), list);
                    }
                    for (index, id) in threads.into_iter().enumerate() {
                        values.insert(Key::Session(id), stamps.get(index + 1).copied().flatten());
                    }
                }
                if keys
                    .iter()
                    .any(|key| matches!(key, Key::ClaudeList | Key::ClaudeSession(_)))
                {
                    let store = claude.clone();
                    let stamps = tokio::task::spawn_blocking(move || store.history_revisions())
                        .await
                        .ok()
                        .and_then(Result::ok);
                    values.insert(Key::ClaudeList, stamps.as_ref().map(|(list, _)| *list));
                    for key in &keys {
                        if let Key::ClaudeSession(id) = key {
                            let stamp = stamps
                                .as_ref()
                                .and_then(|(_, sessions)| sessions.get(id))
                                .copied();
                            values.insert(key.clone(), stamp);
                        }
                    }
                }
                if keys
                    .iter()
                    .any(|key| matches!(key, Key::ZcodeList | Key::ZcodeSession(_)))
                {
                    // A database revision wakes readers. It never conveys transcript
                    // content, nor does it grant access to a session or its project.
                    let stamp = if let Some(entry) = zcode.current() {
                        zcode
                            .read(entry.generation, |store| store.revision())
                            .await
                            .ok()
                            .and_then(|revision| u64::from_str_radix(&revision[..16], 16).ok())
                    } else {
                        None
                    };
                    for key in &keys {
                        if matches!(key, Key::ZcodeList | Key::ZcodeSession(_)) {
                            values.insert(key.clone(), stamp);
                        }
                    }
                }
                if keys.iter().any(|key| {
                    matches!(
                        key,
                        Key::AntigravityList
                            | Key::AntigravitySession(_)
                            | Key::AntigravityAgents(_)
                    )
                }) {
                    let sessions: Vec<_> = keys
                        .iter()
                        .filter_map(|key| match key {
                            Key::AntigravitySession(id) => Some(id.clone()),
                            _ => None,
                        })
                        .collect();
                    let agents = keys
                        .iter()
                        .filter_map(|key| match key {
                            Key::AntigravityAgents(id) => Some(id.clone()),
                            _ => None,
                        })
                        .collect::<Vec<_>>();
                    let stamp = if let Some(entry) = antigravity.current() {
                        antigravity
                            .read(entry.generation, move |store| {
                                store
                                    .watched_revision(&sessions, &agents)
                                    .map_err(|_| crate::api::antigravity::Failure::Unavailable)
                            })
                            .await
                            .ok()
                    } else {
                        None
                    };
                    for key in &keys {
                        if matches!(
                            key,
                            Key::AntigravityList
                                | Key::AntigravitySession(_)
                                | Key::AntigravityAgents(_)
                        ) {
                            values.insert(key.clone(), stamp);
                        }
                    }
                }
                harness::reconcile(&deepseek, &keys, &mut values).await;
                if !values.is_empty() {
                    hub.versions.send_if_modified(|current| {
                        // Settings may have changed while revisions() was pending.
                        values.insert(Key::Clients, current[&Key::Clients]);
                        values.insert(Key::DisplayPreferences, current[&Key::DisplayPreferences]);
                        if **current == values {
                            return false;
                        }
                        *current = Arc::new(values);
                        true
                    });
                }
                drop(hub);
                tokio::time::sleep(Duration::from_secs(1)).await;
            }
        }));
        hub
    }

    pub fn clients_changed(&self) {
        self.versions.send_modify(|versions| {
            let next = versions[&Key::Clients].unwrap_or_default().wrapping_add(1);
            Arc::make_mut(versions).insert(Key::Clients, Some(next));
        });
    }

    pub fn display_changed(&self, revision: u64) {
        self.versions.send_modify(|versions| {
            Arc::make_mut(versions).insert(Key::DisplayPreferences, Some(revision));
        });
    }

    pub(crate) fn list_changed(&self, provider: Provider) {
        let _ = self.live_invalidations.send(Invalidation::List(provider));
    }

    pub fn invalidate_session(&self, thread_id: Uuid) {
        if !thread_id.is_nil() {
            let _ = self
                .live_invalidations
                .send(Invalidation::Session(thread_id));
        }
    }

    pub(crate) fn invalidate_claude(&self, id: Uuid, login: &str) {
        let _ = self.live_invalidations.send(Invalidation::Claude {
            id,
            login: login.to_owned(),
        });
    }

    pub(crate) fn subscribe_session_invalidations(&self) -> broadcast::Receiver<Invalidation> {
        self.live_invalidations.subscribe()
    }
}

struct Registration(Arc<Updates>, Uuid);
impl Drop for Registration {
    fn drop(&mut self) {
        self.0.watched.lock().unwrap().remove(&self.1);
    }
}

fn subscribe(service: Arc<Gateway>, headers: HeaderMap, keys: Vec<Key>) -> mpsc::Receiver<String> {
    let (send, receive) = mpsc::channel(1);
    let hub = service.updates.clone();
    let mut versions = hub.versions.subscribe();
    let mut live_invalidations = hub.live_invalidations.subscribe();
    let guard = Registration(hub.clone(), Uuid::new_v4());
    hub.watched.lock().unwrap().insert(guard.1, keys.clone());
    tokio::spawn(
        service
            .shutdown
            .clone()
            .run_until_cancelled_owned(async move {
                let _guard = guard;
                let _listeners: Vec<_> = keys.iter().filter_map(|key| match key {
                    Key::DeepseekSession { generation, id } => hub.watch_deepseek(&service.deepseek, *generation, id),
                    _ => None,
                }).collect();
                // Terminal stamps are private to this login, never part of the
                // shared version map even if another user picked the same UUID.
                let mut terminal_stamps = Versions::new();
                let mut last = Versions::new();
                let mut sent = Instant::now();
                while let Some(login) = service.auth.session_owner(&headers) {
                    let current = versions.borrow_and_update().clone();
                    let mut changed = Vec::new();
                    let mut unavailable = Vec::new();
                    for (index, key) in keys.iter().enumerate() {
                        if let Key::Terminal { host, thread, id, pty } = key {
                            let stamp = if crate::workspace::local_access(&service) {
                                if host=="local" {service.terminals.revision(&login, *thread, *id, *pty).await}
                                else {
                                    #[cfg(target_os="linux")]
                                    { service.terminals.remote.revision(&crate::terminals::remote::Key{owner:login.clone(),host:host.clone(),thread:*thread,id:*id}, *pty).await }
                                    #[cfg(not(target_os="linux"))]
                                    { None }
                                }
                            } else { None };
                            if terminal_stamps.insert(key.clone(), stamp) != Some(stamp) {
                                if stamp.is_some() { changed.push(index) } else { unavailable.push(index) }
                            }
                            continue;
                        }
                        if let Some(stamp) = current.get(key)
                            && last.get(key) != Some(stamp)
                        {
                            if stamp.is_some() {
                                changed.push(index);
                            } else {
                                unavailable.push(index);
                            }
                        }
                    }
                    last = (*current).clone();
                    let frame = if !changed.is_empty() || !unavailable.is_empty() {
                        Some(json!({"changed":changed,"unavailable":unavailable}))
                    } else if sent.elapsed() >= Duration::from_secs(15) {
                        Some(json!({"heartbeat":true}))
                    } else {
                        None
                    };
                    if let Some(frame) = frame {
                        if !matches!(
                            timeout(Duration::from_secs(5), send.send(frame.to_string())).await,
                            Ok(Ok(()))
                        ) {
                            break;
                        }
                        sent = Instant::now();
                    }
                    tokio::select! {
                        _=send.closed()=>break,
                        result=versions.changed()=>if result.is_err(){break;},
                        result=live_invalidations.recv()=>{
                            let indices = match result {
                                Ok(Invalidation::List(provider)) => keys.iter().enumerate().filter_map(|(index, key)| {
                                    (key.list_provider() == Some(provider)).then_some(index)
                                }).collect(),
                                Ok(Invalidation::Session(thread_id)) => invalidation_indices(&keys, Some(thread_id)),
                                Ok(Invalidation::Claude { id, login: owner }) if service.local_management && login == owner => {
                                    keys.iter().enumerate().filter_map(|(index, key)| (*key == Key::ClaudeSession(id)).then_some(index)).collect()
                                }
                                Ok(Invalidation::Claude { .. }) => continue,
                                Ok(Invalidation::Deepseek { generation, id }) => {
                                    if !service.deepseek.active(generation) { continue; }
                                    let target = Key::DeepseekSession { generation, id };
                                    keys.iter().enumerate().filter_map(|(index, key)| (*key == target).then_some(index)).collect()
                                }
                                Err(broadcast::error::RecvError::Lagged(_)) => invalidation_indices(&keys, None),
                                Err(broadcast::error::RecvError::Closed) => break,
                            };
                            if !indices.is_empty() {
                                if service.auth.session_owner(&headers).as_deref() != Some(login.as_str()) { break; }
                                let frame = json!({"changed":indices,"unavailable":[]});
                                if !matches!(
                                    timeout(Duration::from_secs(5), send.send(frame.to_string())).await,
                                    Ok(Ok(()))
                                ) {
                                    break;
                                }
                                sent = Instant::now();
                            }
                        }
                        _=tokio::time::sleep(Duration::from_millis(350)), if !terminal_stamps.is_empty()=>{},
                        _=tokio::time::sleep(Duration::from_secs(5))=>{},
                    }
                }
            }),
    );
    receive
}

impl Key {
    fn list_provider(&self) -> Option<Provider> {
        match self {
            Self::List => Some(Provider::Codex),
            Self::ClaudeList => Some(Provider::Claude),
            Self::DeepseekList(_) => Some(Provider::Deepseek),
            Self::ZcodeList => Some(Provider::Zcode),
            Self::AntigravityList => Some(Provider::Antigravity),
            _ => None,
        }
    }
}

fn invalidation_indices(keys: &[Key], thread_id: Option<Uuid>) -> Vec<usize> {
    keys.iter()
        .enumerate()
        .filter_map(|(index, key)| match key {
            _ if thread_id.is_none() && key.list_provider().is_some() => Some(index),
            Key::Session(id) if thread_id.is_none_or(|expected| *id == expected) => Some(index),
            Key::ClaudeSession(_) if thread_id.is_none() => Some(index),
            Key::DeepseekSession { .. } if thread_id.is_none() => Some(index),
            Key::AntigravitySession(id)
                if thread_id.is_none_or(|expected| expected.to_string() == *id) =>
            {
                Some(index)
            }
            Key::Activity(ids) if thread_id.is_none_or(|id| ids.binary_search(&id).is_ok()) => {
                Some(index)
            }
            _ => None,
        })
        .collect()
}

pub async fn stream(
    State(service): State<Arc<Gateway>>,
    uri: Uri,
    headers: HeaderMap,
    Json(input): Json<Subscription>,
) -> Response {
    use tokio_stream::StreamExt;
    let Some(keys) = input.keys(&service).filter(|_| uri.query().is_none()) else {
        return StatusCode::BAD_REQUEST.into_response();
    };
    let Ok(permit) = service.updates.slots.clone().try_acquire_owned() else {
        return StatusCode::TOO_MANY_REQUESTS.into_response();
    };
    let receive = subscribe(service, headers, keys);
    Sse::new(
        tokio_stream::wrappers::ReceiverStream::new(receive).map(move |frame| {
            let _hold = &permit;
            Ok::<_, Infallible>(Event::default().data(frame))
        }),
    )
    .into_response()
}

pub(crate) fn wants_websocket(headers: &HeaderMap) -> bool {
    headers.contains_key(header::UPGRADE)
        || headers
            .keys()
            .any(|name| name.as_str().starts_with("sec-websocket-"))
        || headers.get_all(header::CONNECTION).iter().any(|value| {
            value.to_str().is_ok_and(|text| {
                text.split(',')
                    .any(|item| item.trim().eq_ignore_ascii_case("upgrade"))
            })
        })
}

pub(crate) fn valid_protocol(headers: &HeaderMap, name: &str, csrf: &str) -> bool {
    if headers.get_all(header::ORIGIN).iter().count() != 1
        || headers
            .get_all(header::SEC_WEBSOCKET_PROTOCOL)
            .iter()
            .count()
            != 1
    {
        return false;
    }
    let mut protocols = headers
        .get(header::SEC_WEBSOCKET_PROTOCOL)
        .and_then(|value| value.to_str().ok())
        .unwrap_or_default()
        .split(',')
        .map(str::trim);
    protocols.next() == Some(name)
        && protocols
            .next()
            .is_some_and(|token| bool::from(token.as_bytes().ct_eq(csrf.as_bytes())))
        && protocols.next().is_none()
}

pub async fn get_updates(
    State(service): State<Arc<Gateway>>,
    Extension(client): Extension<RequestClient>,
    request: Request,
) -> Response {
    use axum::body::HttpBody;
    let (mut parts, body) = request.into_parts();
    if parts.method != Method::GET {
        return StatusCode::METHOD_NOT_ALLOWED.into_response();
    }
    // A failed WebSocket handshake must never downgrade to the native stream.
    if wants_websocket(&parts.headers) {
        let upgrade = match WebSocketUpgrade::from_request_parts(&mut parts, &service).await {
            Ok(upgrade) => upgrade,
            Err(rejection) => return rejection.into_response(),
        };
        return socket(service, parts.uri, parts.headers, upgrade);
    }
    if parts.uri.query().is_some()
        || parts.headers.contains_key(header::TRANSFER_ENCODING)
        || parts.headers.get_all(header::CONTENT_LENGTH).iter().count() > 1
        || parts
            .headers
            .get(header::CONTENT_LENGTH)
            .is_some_and(|length| length != "0")
        || body.size_hint().exact() != Some(0)
    {
        return StatusCode::BAD_REQUEST.into_response();
    }
    let Ok(permit) = service.updates.slots.clone().try_acquire_owned() else {
        return StatusCode::TOO_MANY_REQUESTS.into_response();
    };
    let mut changes = service.mobile_events.changes();
    // Deliver one baseline. Subsequent writes coalesce while a client is slow.
    changes.mark_changed();
    let state = (service, parts.headers, changes, permit);
    let events = futures_util::stream::unfold(state, move |mut state| async move {
        let (service, headers, changes, _) = &mut state;
        let event = tokio::select! {
            biased;
            _ = service.shutdown.cancelled() => return None,
            _ = service.auth.access_revoked(headers, client) => return None,
            result = changes.changed() => {
                result.ok()?;
                Event::default().data("changed")
            }
            _ = tokio::time::sleep(Duration::from_secs(12)) => Event::default().comment("heartbeat"),
        };
        Some((Ok::<_, Infallible>(event), state))
    });
    ([("x-accel-buffering", "no")], Sse::new(events)).into_response()
}

fn socket(
    service: Arc<Gateway>,
    uri: Uri,
    headers: HeaderMap,
    upgrade: WebSocketUpgrade,
) -> Response {
    let Some(session) = service.auth.session(&headers) else {
        return StatusCode::UNAUTHORIZED.into_response();
    };
    if uri.query().is_some() || !valid_protocol(&headers, PROTOCOL, &session.csrf) {
        return StatusCode::FORBIDDEN.into_response();
    }
    let Ok(permit) = service.updates.slots.clone().try_acquire_owned() else {
        return StatusCode::TOO_MANY_REQUESTS.into_response();
    };
    upgrade
        .protocols([PROTOCOL])
        .max_message_size(60000)
        .max_frame_size(60000)
        .on_upgrade(move |socket| async move {
            let _permit = permit;
            let shutdown = service.shutdown.clone();
            shutdown
                .run_until_cancelled(forward(socket, service, headers))
                .await;
        })
}

async fn forward(
    mut socket: axum::extract::ws::WebSocket,
    service: Arc<Gateway>,
    headers: HeaderMap,
) {
    let Ok(Some(Ok(Message::Text(body)))) = timeout(Duration::from_secs(5), socket.recv()).await
    else {
        return;
    };
    let Some(keys) = serde_json::from_str::<Subscription>(&body)
        .ok()
        .and_then(|subscription| subscription.keys(&service))
    else {
        let _ = socket
            .send(Message::Close(Some(CloseFrame {
                code: 1008,
                reason: "Invalid subscription".into(),
            })))
            .await;
        return;
    };
    let mut updates = subscribe(service, headers, keys);
    loop {
        tokio::select! {
            incoming=socket.recv()=>if !matches!(incoming,Some(Ok(Message::Ping(_)|Message::Pong(_)))){break;},
            event=updates.recv()=>{
                let Some(frame)=event else {break};
                if !matches!(timeout(Duration::from_secs(5),socket.send(Message::Text(frame.into()))).await,Ok(Ok(()))){break;}
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn activity_wakes_only_for_members_and_recovers_after_lag() {
        let id = Uuid::new_v4();
        let other = Uuid::new_v4();
        let keys = [
            Key::List,
            Key::Activity(Arc::from([id])),
            Key::Session(other),
        ];
        assert_eq!(invalidation_indices(&keys, Some(id)), vec![1]);
        assert_eq!(invalidation_indices(&keys, Some(other)), vec![2]);
        assert_eq!(invalidation_indices(&keys, None), vec![0, 1, 2]);
    }

    #[test]
    fn live_invalidation_targets_only_the_matching_session_subscription() {
        let first = Uuid::new_v4();
        let second = Uuid::new_v4();
        let keys = [
            Key::Clients,
            Key::Session(first),
            Key::Session(second),
            Key::ClaudeSession(second),
        ];

        assert_eq!(invalidation_indices(&keys, Some(second)), vec![2]);
        assert!(invalidation_indices(&keys, Some(Uuid::new_v4())).is_empty());
    }

    #[test]
    fn lagged_live_invalidation_resynchronizes_subscribed_lists_and_sessions() {
        let first = Uuid::new_v4();
        let keys = [Key::Clients, Key::List, Key::Session(first)];

        assert_eq!(invalidation_indices(&keys, None), vec![1, 2]);
    }

    #[tokio::test]
    async fn publishes_only_non_nil_session_invalidations() {
        let (live_invalidations, _) = broadcast::channel(64);
        let updates = Updates {
            slots: Arc::new(Semaphore::new(32)),
            watched: Mutex::default(),
            versions: watch::channel(Arc::default()).0,
            live_invalidations,
            harness: harness::Listeners::default(),
        };
        let mut incoming = updates.live_invalidations.subscribe();
        let thread_id = Uuid::new_v4();

        updates.invalidate_session(thread_id);
        assert_eq!(
            incoming.recv().await.unwrap(),
            Invalidation::Session(thread_id)
        );
        updates.invalidate_claude(thread_id, "login");
        assert_eq!(
            incoming.recv().await.unwrap(),
            Invalidation::Claude {
                id: thread_id,
                login: "login".into()
            }
        );
        updates.invalidate_session(Uuid::nil());
        assert!(
            timeout(Duration::from_millis(20), incoming.recv())
                .await
                .is_err()
        );
    }
}
