//! Bounded, opt-in timing data for the independent Test build. No request contents.
use std::{collections::VecDeque, sync::{Mutex, OnceLock, atomic::{AtomicBool, Ordering}}, time::{Instant, SystemTime, UNIX_EPOCH}};
static ENABLED: AtomicBool = AtomicBool::new(false);
fn rows() -> &'static Mutex<VecDeque<serde_json::Value>> {
    static ROWS: OnceLock<Mutex<VecDeque<serde_json::Value>>> = OnceLock::new();
    ROWS.get_or_init(|| Mutex::new(VecDeque::new()))
}
pub(crate) fn enable(value: bool) { ENABLED.store(value, Ordering::Relaxed); }
pub(crate) fn record(stage: &'static str, state: &'static str, elapsed: u128) {
    if !ENABLED.load(Ordering::Relaxed) { return; }
    let mut rows = rows().lock().unwrap();
    if rows.len() == 256 { rows.pop_front(); }
    rows.push_back(serde_json::json!({"timeMs":SystemTime::now().duration_since(UNIX_EPOCH).unwrap_or_default().as_millis(),
        "stage":stage,"state":state,"elapsedMs":elapsed}));
}
pub(crate) fn snapshot() -> String { serde_json::to_string(&*rows().lock().unwrap()).unwrap_or_else(|_| "[]".into()) }
pub(crate) struct Span(&'static str, Instant);
impl Span {
    pub(crate) fn new(stage: &'static str) -> Self {
        record(stage, "start", 0); Self(stage, Instant::now())
    }
}
impl Drop for Span { fn drop(&mut self) { record(self.0, "end", self.1.elapsed().as_millis()); } }
