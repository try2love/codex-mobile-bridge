use super::{Console, append_archive, archive_scope};
use crate::{
    client_profiles::ClientProfiles,
    verified_path::{
        FileIdentity, directory_metadata, file_identity, is_reparse, read_verified_file,
    },
};
use anyhow::{Context, Result, ensure};
use bridge_codex::accounts::{api_models, local_api_candidates, valid_model_id};
use bridge_platform::LocalDirectoryIdentity;
use bridge_storage::{ApiArchive, ApiArchiveChange, ApiConnection};
use serde::Deserialize;
use serde_json::{Value, json};
use sha2::{Digest, Sha256};
use std::path::Path;
use tokio::task::spawn_blocking;
use uuid::Uuid;
use zeroize::Zeroizing;

#[cfg(test)]
mod tests;

#[derive(Deserialize)]
#[serde(
    tag = "action",
    rename_all = "camelCase",
    rename_all_fields = "camelCase",
    deny_unknown_fields
)]
enum Request {
    Scan {
        source: String,
    },
    Models {
        candidate_id: String,
    },
    Import {
        candidate_id: String,
        name: String,
        model: String,
    },
}

#[derive(PartialEq)]
struct Source {
    entry: String,
    target: [u8; 32],
    requested: String,
    directory: LocalDirectoryIdentity,
}

struct Input {
    identity: FileIdentity,
    bytes: Zeroizing<Vec<u8>>,
}

struct Candidate {
    name: String,
    model: String,
    connection: ApiConnection,
}

#[derive(PartialEq)]
struct Stamp {
    config: Option<FileIdentity>,
    auth: Option<FileIdentity>,
    digest: [u8; 32],
}

// The console keeps one set of opaque selectors and file evidence, no keys.
pub(in crate::desktop) struct Scan {
    source: Source,
    stamp: Stamp,
    revision: String,
    ids: Vec<String>,
}

impl Source {
    fn resolve(profiles: &ClientProfiles, entry: String, requested: String) -> Result<Self> {
        let home = profiles.account_home(&entry)?;
        let target = archive_scope(&entry, &home)?;
        let directory = profiles.account_source(&home, &requested)?;
        Ok(Self {
            entry,
            target,
            requested,
            directory,
        })
    }

    fn read_file(&self, name: &str) -> Result<Option<Input>> {
        let path = Path::new(&self.directory.canonical_path).join(name);
        let Some(metadata) = directory_metadata(&path)? else {
            return Ok(None);
        };
        ensure!(
            metadata.is_file() && !is_reparse(&metadata),
            "拒绝读取链接或特殊配置文件"
        );
        let identity = file_identity(&path, &metadata)?;
        ensure!(identity.links == 1, "拒绝读取多重链接的配置文件");
        let bytes = Zeroizing::new(
            read_verified_file(&path, Some(&self.directory), 1024 * 1024, "Codex 配置")?
                .context("配置已消失，请重新扫描")?,
        );
        ensure!(
            file_identity(&path, &std::fs::symlink_metadata(&path)?)? == identity,
            "配置文件已变化"
        );
        Ok(Some(Input { identity, bytes }))
    }

    fn read(&self, profiles: &ClientProfiles) -> Result<(Stamp, Vec<Candidate>)> {
        ensure!(
            Self::resolve(profiles, self.entry.clone(), self.requested.clone())? == *self,
            "扫描目录或账号入口已变化"
        );
        let config = self.read_file("config.toml")?;
        let auth = self.read_file("auth.json")?;
        ensure!(
            config.is_some() || auth.is_some(),
            "目录中没有找到 config.toml 或 auth.json"
        );
        let mut digest = Sha256::new();
        for file in [&config, &auth].into_iter().flatten() {
            digest.update(Sha256::digest(file.bytes.as_slice()));
        }
        let stamp = Stamp {
            config: config.as_ref().map(|file| file.identity),
            auth: auth.as_ref().map(|file| file.identity),
            digest: digest.finalize().into(),
        };
        let rows = local_api_candidates(
            config.as_ref().map(|input| input.bytes.as_slice()),
            auth.as_ref().map(|input| input.bytes.as_slice()),
        )?;
        let candidates = rows
            .into_iter()
            .filter_map(|row| {
                let connection = ApiConnection::new(&row.base_url, Zeroizing::new(row.key)).ok()?;
                Some(Candidate {
                    name: row.name,
                    model: row.model,
                    connection,
                })
            })
            .collect();
        Ok((stamp, candidates))
    }
}

impl Scan {
    fn verify(&self, profiles: &ClientProfiles) -> Result<Vec<Candidate>> {
        let (stamp, candidates) = self.source.read(profiles)?;
        ensure!(self.stamp == stamp, "本机配置已变化，请重新扫描");
        Ok(candidates)
    }

    fn archive(&self, profiles: &ClientProfiles) -> Result<ApiArchive> {
        let archive = ApiArchive::read(&profiles.directory, self.source.target)?;
        archive.require_revision(&self.revision)?;
        Ok(archive)
    }

    fn snapshot(&mut self, archive: ApiArchive, candidates: &[Candidate]) -> Result<Value> {
        self.revision = archive.revision().into();
        self.ids.clear();
        let mut rows = Vec::new();
        for row in candidates {
            let id = Uuid::new_v4().simple().to_string();
            rows.push(json!({
                "id": id, "kind": "api", "name": row.name,
                "baseUrl": row.connection.base_url, "model": row.model,
                "canImport": true, "imported": archive.contains_codex_api(&row.connection, &row.model),
            }));
            self.ids.push(id);
        }
        let mut response = json!({"apiArchiveOnly":true,"accounts":[],"discovery":{
            "source": self.source.directory.canonical_path, "candidates": rows,
        }});
        append_archive(&mut response, archive)?;
        Ok(response)
    }

    fn select(
        &self,
        profiles: &ClientProfiles,
        id: &str,
    ) -> Result<(ApiArchive, Vec<Candidate>, usize)> {
        let index = self
            .ids
            .iter()
            .position(|item| item == id)
            .context("请重新选择扫描结果")?;
        let archive = self.archive(profiles)?;
        let rows = self.verify(profiles)?;
        let row = rows.get(index).context("请重新扫描配置")?;
        ensure!(
            !archive.contains_codex_api(&row.connection, &row.model),
            "此 API 配置已导入"
        );
        Ok((archive, rows, index))
    }

    fn import(
        &mut self,
        profiles: &ClientProfiles,
        id: &str,
        name: String,
        model: String,
    ) -> Result<Value> {
        ensure!(valid_model_id(&model), "请填写有效模型 ID");
        let (archive, mut rows, index) = self.select(profiles, id)?;
        rows[index].model.clone_from(&model);
        let connection = &rows[index].connection;
        ensure!(
            !archive.contains_codex_api(connection, &model),
            "此 API 配置已导入"
        );
        let change = ApiArchiveChange::AddApi {
            id: None,
            name,
            model,
            base_url: connection.base_url.clone(),
            api_key: connection.key.clone(),
        };
        let updated = ApiArchive::update(
            &profiles.directory,
            self.source.target,
            &self.revision,
            change,
            || {
                #[cfg(windows)]
                super::codex::protect_archive(&profiles.directory, self.source.target, None)?;
                self.verify(profiles).map(|_| ())
            },
        )?;
        self.snapshot(updated, &rows)
    }
}

impl Console {
    pub(super) async fn api_discovery(
        &self,
        entry: String,
        revision: String,
        value: Value,
    ) -> Result<Value> {
        let request: Request =
            serde_json::from_value(value).map_err(|_| anyhow::anyhow!("配置扫描请求无效"))?;
        let mut session = self
            .api_scan
            .clone()
            .try_lock_owned()
            .context("请等待当前配置操作完成")?;
        let profiles = self.local_profiles();
        if let Request::Scan { source } = request {
            *session = None;
            let source = spawn_blocking({
                let profiles = profiles.clone();
                move || Source::resolve(&profiles, entry, source)
            })
            .await??;
            if archive_scope(&source.entry, &source.directory)? != source.target {
                let app = self
                    .live_event_app
                    .read()
                    .ok()
                    .and_then(|app| app.clone())
                    .context("需要主窗口确认扫描目录")?;
                let path =
                    bridge_transport::safe_confirmation_text(&source.directory.canonical_path);
                let prompt = format!(
                    "读取以下目录中的 config.toml 和 auth.json，用于选择可导入的 API 配置？\n\n{path}"
                );
                ensure!(
                    crate::confirmation::ask(&app, "扫描本机配置", prompt, "扫描配置", "取消")
                        .await?,
                    "已取消扫描"
                );
            }
            return spawn_blocking(move || {
                let archive = ApiArchive::read(&profiles.directory, source.target)?;
                archive.require_revision(&revision)?;
                let (stamp, rows) = source.read(&profiles)?;
                let mut scan = Scan {
                    source,
                    stamp,
                    revision,
                    ids: Vec::new(),
                };
                scan.verify(&profiles)?;
                let response = scan.snapshot(archive, &rows)?;
                *session = Some(scan);
                Ok(response)
            })
            .await?;
        }
        let scan = session.as_ref().context("请先扫描配置")?;
        ensure!(
            entry == scan.source.entry && scan.revision == revision,
            "账号入口或档案已变化，请重新扫描"
        );
        match request {
            Request::Import {
                candidate_id,
                name,
                model,
            } => {
                let guard = self.acquire_write_gate().await;
                spawn_blocking(move || {
                    let _write = guard;
                    session.as_mut().context("请先扫描配置")?.import(
                        &profiles,
                        &candidate_id,
                        name,
                        model,
                    )
                })
                .await?
            }
            Request::Models { candidate_id } => {
                let _permit = self
                    .status_reads
                    .try_acquire()
                    .context("本机读取请求过多，请稍后重试")?;
                let (session, connection) = spawn_blocking({
                    let profiles = profiles.clone();
                    move || -> Result<_> {
                        let (_, mut rows, index) = session
                            .as_ref()
                            .context("请先扫描配置")?
                            .select(&profiles, &candidate_id)?;
                        Ok((session, rows.swap_remove(index).connection))
                    }
                })
                .await??;
                let models = api_models(&connection.base_url, &connection.key).await?;
                drop(connection);
                spawn_blocking(move || -> Result<_> {
                    let scan = session.as_ref().context("请先扫描配置")?;
                    scan.verify(&profiles)?;
                    scan.archive(&profiles)?;
                    let ids: Vec<_> = models.into_iter().map(|model| model.id).collect();
                    Ok(json!({"models":ids}))
                })
                .await?
            }
            Request::Scan { .. } => unreachable!(),
        }
    }
}
