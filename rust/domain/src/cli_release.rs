use serde::{Deserialize, Serialize};
use uuid::Uuid;

#[derive(Clone, Copy, Debug, Deserialize, Eq, PartialEq, Serialize)]
#[serde(rename_all = "lowercase")]
pub enum Mode {
    Wait,
    Stop,
    Check,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Request {
    pub id: Uuid,
    pub mode: Mode,
    pub connections: Vec<Uuid>,
}

#[derive(Clone, Copy, Debug, Deserialize, Eq, PartialEq, Serialize)]
#[serde(rename_all = "lowercase")]
pub enum Status {
    Waiting,
    Releasing,
    Released,
    Detached,
    Unknown,
    Failed,
    Superseded,
}

#[derive(Clone, Copy, Debug, Deserialize, Eq, PartialEq, Serialize)]
pub struct Target {
    pub key: Uuid,
    pub thread: Uuid,
    pub binding: [u8; 32],
}

#[derive(Clone, Copy, Debug, Deserialize, Eq, PartialEq, Serialize)]
pub struct Item {
    pub request: Uuid,
    pub mode: Mode,
    pub target: Target,
    pub status: Status,
    pub observes: Option<(Uuid, Status)>,
}

#[derive(Clone, Copy)]
pub struct Scope {
    pub profile: [u8; 32],
    pub instance: Uuid,
    pub provider: Provider,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Provider {
    Codex,
    Claude,
}

/// Only the caller that reserved the whole selection may schedule work.
pub enum Reservation {
    New(Vec<Item>),
    Existing(Vec<Item>),
}
