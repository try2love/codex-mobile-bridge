use super::catalog::{Release, Target, valid_digest};
use crate::client_profiles::directory_identity;
use crate::verified_path::{
    FileIdentity, directory_metadata, file_identity, file_identity_from_handle, is_reparse,
};
use anyhow::{Context, Result, ensure};
use bridge_platform::{LocalDirectoryIdentity, open_readonly_file_nofollow};
use bridge_providers::updates::Version;
use serde_json::{Value, json};
use sha2::{Digest, Sha256};
use std::{
    collections::BTreeSet,
    fs,
    io::Read,
    path::{Path, PathBuf},
};
use tempfile::TempPath;

const CHANGED: &str = "下载缓存已变化，请刷新后重试。";

#[derive(Clone)]
pub(super) struct Cache {
    path: PathBuf,
    identity: LocalDirectoryIdentity,
    target: Target,
}

pub(super) struct Selection {
    files: Vec<(String, FileIdentity)>,
    pub(super) bytes: u64,
}

impl Cache {
    pub(super) fn open(root: &Path, target: Target, create: bool) -> Result<Option<Self>> {
        let parent = directory_identity(root)?;
        let path = root.join("desktop-updates");
        if directory_metadata(&path)?.is_none() {
            if !create {
                return Ok(None);
            }
            let builder = &mut fs::DirBuilder::new();
            #[cfg(unix)]
            {
                use std::os::unix::fs::DirBuilderExt;
                builder.mode(0o700);
            }
            builder.create(&path).context("无法创建下载缓存。")?;
        }
        let identity = directory_identity(&path).context("无法核验下载缓存目录。")?;
        ensure!(directory_identity(root)? == parent, CHANGED);
        Ok(Some(Self {
            path,
            identity,
            target,
        }))
    }

    fn check(&self) -> Result<()> {
        ensure!(directory_identity(&self.path)? == self.identity, CHANGED);
        Ok(())
    }

    pub(super) fn id(release: &Release) -> String {
        format!(
            "verified-{}-{}-{}",
            release.archive.sha256, release.version, release.archive.name
        )
    }

    fn package<'a>(&self, id: &'a str) -> Option<(&'a str, &'static str)> {
        let (digest, rest) = id.strip_prefix("verified-")?.split_once('-')?;
        if !valid_digest(digest) {
            return None;
        }
        if self.target.os == "windows"
            && self.target.arch == "x64"
            && let Some((version, name)) = rest.split_once("-Codex-Mobile-Bridge-")
        {
            Version::parse(version).ok()?;
            return (name == format!("{version}-Windows-x64-Setup.exe"))
                .then_some((version, "exe"));
        }
        let version = rest.strip_suffix(&self.target.name())?.strip_suffix('-')?;
        Version::parse(version).ok()?;
        Some((version, self.target.format))
    }

    fn inspect(&self, id: &str) -> Result<Option<(u64, FileIdentity)>> {
        ensure!(self.package(id).is_some(), "缓存文件名无效。");
        let path = self.path.join(id);
        let Some(metadata) = directory_metadata(&path)? else {
            return Ok(None);
        };
        ensure!(
            metadata.is_file() && !is_reparse(&metadata),
            "拒绝操作链接或非普通缓存文件。"
        );
        Ok(Some((metadata.len(), file_identity(&path, &metadata)?)))
    }

    pub(super) fn list(&self) -> Result<Value> {
        self.check()?;
        let mut entries = Vec::new();
        let mut total = 0_u64;
        for item in fs::read_dir(&self.path)? {
            let Some(id) = item?.file_name().to_str().map(str::to_owned) else {
                continue;
            };
            let Some((version, format)) = self.package(&id) else {
                continue;
            };
            let Some((size, _)) = self.inspect(&id)? else {
                continue;
            };
            total = total.checked_add(size).context("下载缓存过大。")?;
            entries.push(json!({"id":id, "version":version, "size":size,
                "platform":self.target.platform, "arch":self.target.arch, "format":format, "inUse":false}));
        }
        self.check()?;
        entries.sort_by(|a, b| a["id"].as_str().cmp(&b["id"].as_str()));
        Ok(json!({"entries":entries, "totalBytes":total}))
    }

    pub(super) fn select(&self, ids: Vec<String>) -> Result<Selection> {
        self.check()?;
        ensure!(!ids.is_empty(), "请选择要删除的缓存。");
        let mut files = Vec::new();
        let mut bytes = 0_u64;
        let mut seen = BTreeSet::new();
        for id in ids {
            ensure!(seen.insert(id.clone()), "重复选择缓存文件。");
            let (size, identity) = self.inspect(&id)?.context(CHANGED)?;
            bytes = bytes.checked_add(size).context("下载缓存过大。")?;
            files.push((id, identity));
        }
        Ok(Selection { files, bytes })
    }

    pub(super) fn delete(&self, selected: &Selection) -> Result<()> {
        self.check()?;
        // Reject a changed batch before removing its first file, then check each immediately again.
        for (id, identity) in &selected.files {
            ensure!(self.inspect(id)?.context(CHANGED)?.1 == *identity, CHANGED);
        }
        for (id, identity) in &selected.files {
            self.check()?;
            ensure!(self.inspect(id)?.context(CHANGED)?.1 == *identity, CHANGED);
            fs::remove_file(self.path.join(id)).context("无法删除缓存，请刷新后重试。")?;
        }
        Ok(())
    }

    pub(super) fn reuse(&self, release: &Release) -> Result<Option<PathBuf>> {
        self.check()?;
        let id = Self::id(release);
        let Some((size, identity)) = self.inspect(&id)? else {
            return Ok(None);
        };
        let path = self.path.join(&id);
        let file = open_readonly_file_nofollow(&path)?;
        ensure!(
            file_identity_from_handle(&file, &file.metadata()?)? == identity,
            CHANGED
        );
        let mut hash = Sha256::new();
        let read = std::io::copy(&mut file.take(release.archive.size + 1), &mut hash)?;
        self.check()?;
        ensure!(self.inspect(&id)?.context(CHANGED)?.1 == identity, CHANGED);
        ensure!(
            size == release.archive.size
                && read == size
                && hex::encode(hash.finalize()) == release.archive.sha256,
            "缓存校验失败，请删除该缓存后重新下载。"
        );
        Ok(Some(path))
    }

    pub(super) fn temporary(&self) -> Result<(tokio::fs::File, TempPath)> {
        self.check()?;
        let (file, path) = tempfile::Builder::new()
            .prefix("download-")
            .tempfile_in(&self.path)?
            .into_parts();
        Ok((tokio::fs::File::from_std(file), path))
    }

    pub(super) fn publish(
        &self,
        release: &Release,
        temp: TempPath,
        file: std::fs::File,
    ) -> Result<PathBuf> {
        self.check()?;
        let metadata = fs::symlink_metadata(&temp)?;
        let identity = file_identity_from_handle(&file, &file.metadata()?)?;
        ensure!(
            metadata.is_file()
                && !is_reparse(&metadata)
                && metadata.len() == release.archive.size
                && file_identity(&temp, &metadata)? == identity,
            CHANGED
        );
        let id = Self::id(release);
        let path = self.path.join(&id);
        temp.persist_noclobber(&path)
            .context("下载缓存已存在或无法写入。")?;
        self.check()?;
        ensure!(self.inspect(&id)?.context(CHANGED)?.1 == identity, CHANGED);
        Ok(path)
    }
}
