//! Process-local timing data. Only static milestones, never messages or request contents.
use crate::error::BridgeError;
use std::{collections::VecDeque, sync::{Mutex, OnceLock, atomic::{AtomicBool, Ordering}}, time::{Instant, SystemTime, UNIX_EPOCH}};
static ENABLED: AtomicBool = AtomicBool::new(false);
fn rows() -> &'static Mutex<VecDeque<serde_json::Value>> {
    static ROWS: OnceLock<Mutex<VecDeque<serde_json::Value>>> = OnceLock::new();
    ROWS.get_or_init(|| Mutex::new(VecDeque::new()))
}
fn allowed(stage: &str, state: &str) -> bool {
    let stages = match stage {
        "network.reset" => &["received"][..],
        "api.transport" | "api.bindings" | "api.other" | "business.connect" | "business.authorize"
        | "business.session" | "vnt.settings" | "vnt.local" | "vnt.stream" | "vnt.dns"
        | "vnt.tcp" | "vnt.tls" | "vnt.wss" | "vnt.registration" | "vnt.server"
        | "vnt.quic" | "vnt.service" | "vnt.candidate" | "vnt.probe" | "notice.read" | "notice.snapshot" | "notice.subscribe"
        | "workbench.auth" => &["start", "end", "success", "failed", "timeout", "cancelled", "offline",
            "rejected", "invalid", "http_2xx", "http_401", "http_402", "http_403", "http_429",
            "http_503", "http_5xx", "http_other", "network", "relay", "tls", "forward", "backoff",
            "connected", "disconnected", "websocket", "confirmed", "empty", "refused", "unreachable",
            "configuration", "ipv4", "ipv6", "view_denied", "authorized", "enabled"][..],
        _ => return false,
    };
    stages.contains(&state)
}
pub(crate) fn enable(value: bool) {
    ENABLED.store(value, Ordering::Relaxed);
    if value { bridge_vnt::observe_connections(|stage, state| record(stage, state, 0)); }
}
pub(crate) fn record(stage: &'static str, state: &'static str, elapsed: u128) {
    if !ENABLED.load(Ordering::Relaxed) || !allowed(stage, state) { return; }
    let mut rows = rows().lock().unwrap();
    if rows.len() == 256 { rows.pop_front(); }
    rows.push_back(serde_json::json!({"timeMs":SystemTime::now().duration_since(UNIX_EPOCH).unwrap_or_default().as_millis(),
        "stage":stage,"state":state,"elapsedMs":elapsed}));
}
pub(crate) fn snapshot() -> String { serde_json::to_string(&*rows().lock().unwrap()).unwrap_or_else(|_| "[]".into()) }
pub(crate) fn http(status: u16) -> &'static str {
    match status {
        200..=299 => "http_2xx", 401 => "http_401", 402 => "http_402", 403 => "http_403",
        429 => "http_429", 503 => "http_503", 500..=599 => "http_5xx", _ => "http_other",
    }
}
pub(crate) fn failure(error: &BridgeError) -> &'static str {
    match error {
        BridgeError::Http { status, .. } => http(*status),
        BridgeError::Unauthenticated => "rejected", BridgeError::Tls => "tls",
        BridgeError::Network => "network", BridgeError::Cancelled => "cancelled",
        BridgeError::Relay(_) => "relay", BridgeError::Protocol(_) => "invalid",
        _ => "failed",
    }
}
pub(crate) struct Span(&'static str, Instant);
impl Span {
    pub(crate) fn new(stage: &'static str) -> Self {
        record(stage, "start", 0); Self(stage, Instant::now())
    }
    pub(crate) fn mark(&self, state: &'static str) {
        record(self.0, state, self.1.elapsed().as_millis());
    }
}
impl Drop for Span { fn drop(&mut self) { record(self.0, "end", self.1.elapsed().as_millis()); } }

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_fixed_transport_diagnostics_are_admitted() {
        assert!(allowed("vnt.tcp", "ipv6"));
        assert!(allowed("vnt.candidate", "ipv4"));
        assert!(allowed("vnt.candidate", "timeout"));
        assert!(allowed("vnt.probe", "authorized"));
        assert!(allowed("business.connect", "http_403"));
        assert!(allowed("workbench.auth", "forward"));
        assert!(!allowed("vnt.tcp", "198.51.100.7 token=secret"));
        assert!(!allowed("https://user:password@gateway/?token=secret", "success"));
        assert!(!allowed("notice.read", "chat message body"));
    }
}
