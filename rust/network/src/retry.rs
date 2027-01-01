use std::collections::HashMap;
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

pub const SSH_RETRY_UNAVAILABLE_MESSAGE: &str =
    "SSH 主机暂不可用，正在退避重试；可在账号管理中手动重试。";

pub trait RetryClock: Send + Sync {
    fn now(&self) -> Instant;
    fn wall_seconds(&self) -> f64;
}

#[derive(Default)]
struct SystemClock;

impl RetryClock for SystemClock {
    fn now(&self) -> Instant {
        Instant::now()
    }

    fn wall_seconds(&self) -> f64 {
        SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .unwrap_or_default()
            .as_secs_f64()
    }
}

#[derive(Clone, Debug, PartialEq)]
pub struct RetryStatus {
    pub state: RetryState,
    pub failures: u32,
    pub retry_after_seconds: u64,
    pub next_retry_at: Option<f64>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum RetryState {
    Unknown,
    Online,
    Offline,
    Checking,
}

impl RetryState {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Unknown => "unknown",
            Self::Online => "online",
            Self::Offline => "offline",
            Self::Checking => "checking",
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct RetryBlocked;

impl std::fmt::Display for RetryBlocked {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(SSH_RETRY_UNAVAILABLE_MESSAGE)
    }
}

impl std::error::Error for RetryBlocked {}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum AttemptOutcome {
    Success,
    ApplicationError,
    TransportFailure,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct AttemptToken {
    generation: u64,
    probe: bool,
}

struct RetryInner {
    failures: u32,
    retry_at: Option<Instant>,
    checking: bool,
    verified: bool,
    generation: u64,
}

pub struct ConnectionRetry {
    inner: Mutex<RetryInner>,
    clock: Arc<dyn RetryClock>,
    jitter: Arc<dyn Fn(f64, f64) -> f64 + Send + Sync>,
}

impl ConnectionRetry {
    pub fn new() -> Self {
        Self::with_clock(
            Arc::new(SystemClock),
            Arc::new(|low, high| (low + high) / 2.0),
        )
    }

    pub fn with_clock(
        clock: Arc<dyn RetryClock>,
        jitter: Arc<dyn Fn(f64, f64) -> f64 + Send + Sync>,
    ) -> Self {
        Self {
            inner: Mutex::new(RetryInner {
                failures: 0,
                retry_at: None,
                checking: false,
                verified: false,
                generation: 0,
            }),
            clock,
            jitter,
        }
    }

    pub fn status(&self) -> RetryStatus {
        let inner = self.inner.lock().unwrap();
        let remaining = inner
            .retry_at
            .map(|at| at.saturating_duration_since(self.clock.now()).as_secs_f64())
            .unwrap_or(0.0);
        let retry_after_seconds = if remaining > 0.0 {
            (remaining + 0.999) as u64
        } else {
            0
        };
        RetryStatus {
            state: if inner.checking {
                RetryState::Checking
            } else if inner.failures > 0 {
                RetryState::Offline
            } else if inner.verified {
                RetryState::Online
            } else {
                RetryState::Unknown
            },
            failures: inner.failures,
            retry_after_seconds,
            next_retry_at: (inner.failures > 0).then(|| self.clock.wall_seconds() + remaining),
        }
    }

    pub fn check(&self) -> Result<(), RetryBlocked> {
        let inner = self.inner.lock().unwrap();
        if inner.failures > 0 || inner.checking {
            Err(RetryBlocked)
        } else {
            Ok(())
        }
    }

    pub fn begin(&self, manual: bool) -> Result<AttemptToken, RetryBlocked> {
        let mut inner = self.inner.lock().unwrap();
        let cooling = inner.retry_at.is_some_and(|at| self.clock.now() < at);
        if inner.checking || (inner.failures > 0 && !manual && cooling) {
            return Err(RetryBlocked);
        }
        let probe = manual || inner.failures > 0;
        if probe {
            inner.generation += 1;
            inner.checking = true;
        }
        Ok(AttemptToken {
            generation: inner.generation,
            probe,
        })
    }

    pub fn finish(&self, token: AttemptToken, outcome: AttemptOutcome) {
        let mut inner = self.inner.lock().unwrap();
        match outcome {
            AttemptOutcome::TransportFailure if token.generation == inner.generation => {
                inner.failures += 1;
                let exponent = inner.failures.saturating_sub(1).min(5);
                let multiplier = (self.jitter)(0.8, 1.2);
                let delay = (30.0 * 2_f64.powi(exponent as i32) * multiplier).min(600.0);
                inner.retry_at = Some(self.clock.now() + Duration::from_secs_f64(delay));
                inner.generation += 1;
            }
            AttemptOutcome::Success | AttemptOutcome::ApplicationError => {
                if token.generation == inner.generation {
                    inner.failures = 0;
                    inner.retry_at = None;
                    inner.verified = true;
                }
            }
            AttemptOutcome::TransportFailure => {}
        }
        if token.probe {
            inner.checking = false;
        }
    }
}

impl Default for ConnectionRetry {
    fn default() -> Self {
        Self::new()
    }
}

pub struct HostRetryRegistry {
    entries: Mutex<HashMap<String, Arc<ConnectionRetry>>>,
    clock: Arc<dyn RetryClock>,
    jitter: Arc<dyn Fn(f64, f64) -> f64 + Send + Sync>,
}

impl HostRetryRegistry {
    pub fn new() -> Self {
        Self::with_clock(
            Arc::new(SystemClock),
            Arc::new(|low, high| (low + high) / 2.0),
        )
    }

    pub fn with_clock(
        clock: Arc<dyn RetryClock>,
        jitter: Arc<dyn Fn(f64, f64) -> f64 + Send + Sync>,
    ) -> Self {
        Self {
            entries: Mutex::new(HashMap::new()),
            clock,
            jitter,
        }
    }

    pub fn connection(&self, alias: &str) -> Arc<ConnectionRetry> {
        let mut entries = self.entries.lock().unwrap();
        entries
            .entry(alias.to_string())
            .or_insert_with(|| {
                Arc::new(ConnectionRetry::with_clock(
                    self.clock.clone(),
                    self.jitter.clone(),
                ))
            })
            .clone()
    }
}

impl Default for HostRetryRegistry {
    fn default() -> Self {
        Self::new()
    }
}
