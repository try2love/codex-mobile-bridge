//! Desktop identity reads require a live, verified source, not a conversation.
//! Keep the three sources independent even when they share a Google account.
use super::{
    SURFACES, Store,
    catalog::{self, text},
    native::Endpoint,
    quota,
};
use anyhow::{Result, ensure};
use bridge_platform::{LocalDirectoryIdentity, verified_path::directory_identity};
use serde_json::{Value, json};
use sha2::{Digest, Sha256};
use std::time::{Duration, Instant};
use time::OffsetDateTime;

#[derive(PartialEq, Eq)]
struct Owner {
    directory: LocalDirectoryIdentity,
    endpoint: Endpoint,
}

struct Quota {
    owner: Owner,
    identity: String,
    attempted: Instant,
    checked: Option<i64>,
    groups: Vec<Value>,
    state: &'static str,
}

struct AccountSource {
    key: &'static str,
    label: &'static str,
    folder: &'static str,
    quota: Option<Quota>,
}

struct Report {
    account: Option<Value>,
    group: Value,
}

pub struct AccountSources([AccountSource; 3]);

impl Default for AccountSources {
    fn default() -> Self {
        Self(SURFACES.map(|(key, label, folder)| AccountSource {
            key,
            label,
            folder,
            quota: None,
        }))
    }
}

impl AccountSources {
    // Run in the host's blocking pool. Only the desktop can inspect sources
    // without a database. The gateway must bind the exact registered set.
    pub fn desktop(&mut self, store: &Store, models: Option<bool>) -> Result<Value> {
        self.panel(store, models, None)
    }

    pub fn registered(
        &mut self,
        store: &Store,
        models: Option<bool>,
        identity: &str,
    ) -> Result<Value> {
        let roots = store.registered_directories()?;
        ensure!(Store::directory_digest(&roots)? == identity);
        self.panel(store, models, Some(&roots))
    }

    fn panel(
        &mut self,
        store: &Store,
        models: Option<bool>,
        roots: Option<&[(&str, LocalDirectoryIdentity)]>,
    ) -> Result<Value> {
        let [app, ide, cli] = &mut self.0;
        let (app, ide, cli) = tokio::runtime::Handle::current().block_on(async {
            tokio::join!(
                app.read(store, models, roots),
                ide.read(store, models, roots),
                cli.read(store, models, roots)
            )
        });
        accounts_panel([app, ide, cli].into_iter().flatten(), models.is_some())
    }
}

impl AccountSource {
    fn owner(&self, store: &Store) -> Result<Owner> {
        let root = store.root.join(self.folder);
        let directory = directory_identity(&root)?;
        let endpoint = store.native_endpoint(self.key)?;
        ensure!(directory_identity(&root)? == directory);
        Ok(Owner {
            directory,
            endpoint,
        })
    }

    async fn read_live(
        &mut self,
        store: &Store,
        models: Option<bool>,
        registered: Option<&LocalDirectoryIdentity>,
    ) -> Result<Report> {
        let owner = self.owner(store)?;
        ensure!(registered.is_none_or(|expected| owner.directory == *expected));
        let response = owner.endpoint.rpc("GetUserStatus", json!({})).await?;
        ensure!(self.owner(store)? == owner);
        let status = &response["userStatus"];
        let directory = &owner.directory.object_id;
        let identity = catalog::account_identity(status, self.key, directory)?;
        if self
            .quota
            .as_ref()
            .is_some_and(|cache| cache.owner != owner || cache.identity != identity)
        {
            self.quota = None;
        }
        let email = text(&status["email"]).unwrap_or_default();
        let name = text(&status["name"])
            .or_else(|| text(&status["email"]))
            .unwrap_or("已登录");
        let account = json!({"id":format!("{}:{identity}",self.key),"surface":self.key,
            "name":format!("{} · {name}",self.label),"email":email,"kind":"official",
            "saved":false,"canReadQuota":false,"canSwitch":false});
        let mut group = json!({"surface":self.key,"label":self.label,"models":[]});
        if let Some(refresh) = models {
            if let Ok(mut catalog) = catalog::project(status, self.key, directory) {
                self.apply_quota(store, owner, identity, refresh, &mut catalog)
                    .await?;
                for key in ["models", "notice", "usageSummary"] {
                    if let Some(value) = catalog.get_mut(key) {
                        group[key] = value.take();
                    }
                }
            } else {
                group["notice"] = json!("原客户端模型暂不可用");
            }
        }
        Ok(Report {
            account: Some(account),
            group,
        })
    }

    async fn apply_quota(
        &mut self,
        store: &Store,
        owner: Owner,
        identity: String,
        refresh: bool,
        catalog: &mut Value,
    ) -> Result<()> {
        if refresh
            || self
                .quota
                .as_ref()
                .is_none_or(|q| q.attempted.elapsed() >= Duration::from_secs(60))
        {
            let result = owner
                .endpoint
                .rpc("RetrieveUserQuotaSummary", json!({"forceRefresh":refresh}))
                .await
                .and_then(|response| quota::groups(&response));
            ensure!(self.owner(store)? == owner);
            let after = owner.endpoint.rpc("GetUserStatus", json!({})).await?;
            ensure!(
                self.owner(store)? == owner
                    && catalog::account_identity(
                        &after["userStatus"],
                        self.key,
                        &owner.directory.object_id
                    )? == identity
            );
            let (groups, checked, state) = match result {
                Ok(groups) => (
                    groups,
                    Some(OffsetDateTime::now_utc().unix_timestamp()),
                    "ready",
                ),
                Err(_) => match self.quota.take() {
                    Some(q) if !q.groups.is_empty() => (q.groups, q.checked, "stale"),
                    _ => (vec![], None, "unavailable"),
                },
            };
            self.quota = Some(Quota {
                owner,
                identity,
                attempted: Instant::now(),
                checked,
                groups,
                state,
            });
        }
        if let Some(q) = &self.quota {
            quota::overlay(catalog, &q.groups, q.checked, q.state);
        }
        Ok(())
    }

    async fn read(
        &mut self,
        store: &Store,
        models: Option<bool>,
        roots: Option<&[(&str, LocalDirectoryIdentity)]>,
    ) -> Option<Report> {
        let registered = match roots {
            Some(roots) => Some(&roots.iter().find(|(key, _)| *key == self.key)?.1),
            None => None,
        };
        Some(match self.read_live(store, models, registered).await {
            Ok(report) => report,
            Err(_) => {
                self.quota = None;
                Report {
                    account: None,
                    group: json!({"surface":self.key,"label":self.label,
                    "models":[],"notice":"原生账号暂不可用"}),
                }
            }
        })
    }
}

fn accounts_panel(reports: impl Iterator<Item = Report>, models: bool) -> Result<Value> {
    let mut accounts = Vec::new();
    let mut notices = Vec::new();
    let mut groups = Vec::new();
    for report in reports {
        if let Some(row) = report.account {
            accounts.push(row);
        } else if let Some(label) = report.group["label"].as_str() {
            notices.push(format!("{label}：原生账号暂不可用"));
        }
        groups.push(report.group);
    }
    let active: Vec<_> = accounts.iter().map(|row| &row["id"]).collect();
    let identity = hex::encode(Sha256::digest(serde_json::to_vec(&active)?));
    if models {
        return Ok(
            json!({"models":[],"groups":groups,"cache":{"identity":identity,
            "updatedAt":OffsetDateTime::now_utc().unix_timestamp()}}),
        );
    }
    let names: Vec<_> = accounts
        .iter()
        .filter_map(|row| row["name"].as_str())
        .collect();
    Ok(
        json!({"provider":"antigravity","accounts":accounts,"activeIds":active,
        "activeId":active.first(),"current":{"name":names.join(" / ")},"modelCatalogIdentity":identity,
        "readOnly":true,"canImport":false,"canSwitch":false,"message":notices.join("；"),
        "capabilities":{"addApi":false,"quota":false,"models":!active.is_empty()},
        "enrollmentHint":"请在对应原客户端登录或切换账号，再刷新此页。"}),
    )
}
