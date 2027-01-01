//! The worker owns all enabled accounts. Revisions fence stale consoles, even
//! when a profile is disabled and enabled again between confirmation and save.
use super::access::read;
use anyhow::{Context, Result, ensure};
use bridge_gateway::{CloudConnection, CloudProfile, RunningGateway};
use bridge_storage::{Directory, replace};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use std::collections::{HashMap, HashSet};
use uuid::Uuid;

const FILE: &str = "cloud-web.json";

#[derive(Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(deny_unknown_fields)]
pub(crate) struct Entry {
    pub profile: CloudProfile,
    pub revision: Uuid,
    pub mode: Mode,
}

#[derive(Clone, Copy, Serialize, Deserialize, PartialEq, Eq)]
pub(crate) enum Mode {
    SignedOut,
    Disabled,
    Enabled,
}

#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) enum Action {
    List,
    Add(CloudProfile),
    Change { expected: Entry, mode: Mode },
}

#[derive(Serialize, Deserialize)]
pub(crate) struct Row {
    pub entry: Entry,
    pub state: String,
}

pub(crate) struct Accounts {
    entries: Vec<Entry>,
    active: HashMap<Uuid, CloudConnection>,
}

#[cfg(test)]
#[tokio::test]
async fn stale_console_does_not_enable_an_account_or_affect_other_profiles() -> Result<()> {
    let root = tempfile::tempdir()?;
    let directory = Directory::open(root.path().join("data"))?;
    directory.initialize(&bridge_storage::Profile::new(
        root.path().to_owned(),
        0,
        "cloud-console-password",
    )?)?;
    let gateway = RunningGateway::start(&directory).await?;
    let mut accounts = Accounts::open(&directory, &gateway)?;
    let profile = CloudProfile {
        origin: "https://example.org".into(),
        web_origin: "https://web.example.org".into(),
        account_id: Uuid::new_v4(),
        gateway_id: Uuid::new_v4(),
    };
    let previous: Entry = serde_json::from_value(
        accounts
            .execute(&directory, &gateway, Action::Add(profile.clone()))
            .await?,
    )?;
    let mut second = profile.clone();
    second.gateway_id = Uuid::new_v4();
    assert!(
        accounts
            .execute(&directory, &gateway, Action::Add(second.clone()))
            .await
            .is_err()
    );
    second.account_id = Uuid::new_v4();
    accounts
        .execute(&directory, &gateway, Action::Add(second))
        .await?;
    let change = |mode| Action::Change {
        expected: previous.clone(),
        mode,
    };
    assert!(
        accounts
            .execute(&directory, &gateway, change(Mode::Enabled))
            .await
            .is_err()
    );
    accounts
        .execute(&directory, &gateway, change(Mode::Disabled))
        .await?;
    assert!(
        accounts
            .execute(&directory, &gateway, change(Mode::Enabled))
            .await
            .is_err()
    );
    let restored = Accounts::open(&directory, &gateway)?;
    assert!(restored.active.is_empty());
    assert!(
        restored.entries[0].mode == Mode::Disabled && restored.entries[1].mode == Mode::SignedOut
    );
    gateway.stop().await
}

pub(crate) fn validate_profiles<'a>(
    profiles: impl Iterator<Item = &'a CloudProfile>,
) -> Result<()> {
    let mut accounts = HashSet::new();
    let mut devices = HashSet::new();
    for (index, profile) in profiles.enumerate() {
        ensure!(index < 32, "已达到云账号数量上限");
        profile.validate()?;
        ensure!(
            devices.insert(profile.gateway_id)
                && accounts.insert((&profile.origin, profile.account_id)),
            "账号已登记，请在列表中选择已有设备"
        );
    }
    Ok(())
}

fn validate(entries: &[Entry]) -> Result<()> {
    ensure!(
        entries.iter().all(|entry| !entry.revision.is_nil()),
        "云账号修订号无效"
    );
    validate_profiles(entries.iter().map(|entry| &entry.profile))
}

impl Accounts {
    pub(super) fn open(directory: &Directory, gateway: &RunningGateway) -> Result<Self> {
        let entries: Vec<Entry> = read(&directory.root().join(FILE))?.unwrap_or_default();
        validate(&entries)?;
        let mut active = HashMap::new();
        for item in &entries {
            if item.mode == Mode::Enabled {
                active.insert(
                    item.profile.gateway_id,
                    gateway.cloud_web(item.profile.clone())?,
                );
            }
        }
        Ok(Self { entries, active })
    }

    pub(super) async fn execute(
        &mut self,
        directory: &Directory,
        gateway: &RunningGateway,
        action: Action,
    ) -> Result<Value> {
        if matches!(action, Action::List) {
            let rows: Vec<Row> = self
                .entries
                .iter()
                .map(|entry| {
                    let state = match entry.mode {
                        Mode::Enabled => self
                            .active
                            .get(&entry.profile.gateway_id)
                            .map(CloudConnection::state)
                            .unwrap_or("unavailable"),
                        Mode::Disabled => "disabled",
                        Mode::SignedOut => "signed-out",
                    };
                    Row {
                        entry: entry.clone(),
                        state: state.to_owned(),
                    }
                })
                .collect();
            return Ok(json!(rows));
        }
        let path = directory.root().join(FILE);
        let mut next = self.entries.clone();
        let entry = match action {
            Action::Add(profile) => {
                next.push(Entry {
                    profile,
                    revision: Uuid::new_v4(),
                    mode: Mode::SignedOut,
                });
                next.last().unwrap().clone()
            }
            Action::Change { expected, mode } => {
                let row = next
                    .iter_mut()
                    .find(|e| **e == expected)
                    .context("云账号状态已变化，请刷新")?;
                ensure!(
                    !matches!(
                        (row.mode, mode),
                        (Mode::SignedOut, Mode::Enabled) | (Mode::Enabled, Mode::Enabled)
                    ),
                    "请先登录或关闭网页访问"
                );
                row.mode = mode;
                row.revision = Uuid::new_v4();
                row.clone()
            }
            Action::List => unreachable!(),
        };
        validate(&next)?;
        let id = entry.profile.gateway_id;
        // Revoke the exact in-memory generation before disk I/O. If persistence
        // fails, the old revision stays selectable for a retry, but offline.
        if let Some(connection) = self.active.remove(&id) {
            connection.close().await;
        }
        let stored: Vec<Entry> = read(&path)?.unwrap_or_default();
        ensure!(stored == self.entries, "云账号状态变化，请重新核对网关");
        replace(&path, &serde_json::to_vec(&next)?)
            .context("云账号设置未保存，请修复存储后在重启前重试")?;
        self.entries = next;
        if entry.mode == Mode::Enabled {
            self.active
                .insert(id, gateway.cloud_web(entry.profile.clone())?);
        }
        Ok(json!(entry))
    }

    pub(super) async fn close(self) {
        for (_, connection) in self.active {
            connection.close().await;
        }
    }
}
