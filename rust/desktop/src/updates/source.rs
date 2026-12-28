use super::{
    cache::Cache,
    catalog::{MAX_SIGNATURE_FILE, Release, Target},
};
use anyhow::{Context, Result, bail, ensure};
use bridge_providers::updates::{RELEASES_API, Version};
use reqwest::{
    Client, Response, Url,
    header::{ACCEPT_ENCODING, CONTENT_ENCODING, LOCATION},
};
use serde_json::Value;
use sha2::{Digest, Sha256};
use std::{collections::BTreeMap, path::PathBuf, time::Duration};
use tokio::{io::AsyncWriteExt, time::timeout};

const NETWORK: &str = "无法获取更新，请检查网络后重试。";
const BAD_URL: &str = "更新地址未通过来源检查。";
const BAD_PACKAGE: &str = "更新包校验失败。";
const MAX_PAGE: u64 = 8 * 1024 * 1024;
const MAX_CATALOG: usize = 64 * 1024 * 1024;

// Only the asset endpoint can redirect, and only to the release CDN.
fn asset_redirect(location: &str) -> Result<Url> {
    let url = Url::parse(location).map_err(|_| anyhow::anyhow!(BAD_URL))?;
    ensure!(
        url.scheme() == "https"
            && url.username().is_empty()
            && url.password().is_none()
            && url.port().is_none()
            && url.fragment().is_none()
            && matches!(
                url.host_str(),
                Some(
                    "objects.githubusercontent.com"
                        | "release-assets.githubusercontent.com"
                        | "github-releases.githubusercontent.com"
                )
            ),
        BAD_URL
    );
    Ok(url)
}

#[derive(Default)]
pub(super) struct Source {
    client: std::sync::OnceLock<Client>,
    #[cfg(test)]
    pub(super) live: bool,
    #[cfg(test)]
    pub(super) responses: std::sync::Mutex<std::collections::VecDeque<(String, Response)>>,
}

impl Source {
    fn client(&self) -> Result<&Client> {
        if let Some(client) = self.client.get() {
            return Ok(client);
        }
        let client = Client::builder()
            .user_agent("Codex-Mobile-Bridge")
            .redirect(reqwest::redirect::Policy::none())
            .no_gzip()
            .no_brotli()
            .no_deflate()
            .no_zstd()
            .connect_timeout(Duration::from_secs(10))
            .read_timeout(Duration::from_secs(30))
            .build()
            .context(NETWORK)?;
        Ok(self.client.get_or_init(|| client))
    }

    async fn get(&self, url: &str, limit: u64, asset: bool) -> Result<Response> {
        let client = self.client()?;
        let mut url = Url::parse(url).context(BAD_URL)?;
        for _ in 0..=5 {
            let response = self.request(client, &url).await?;
            if response.status().is_redirection() {
                ensure!(asset, BAD_URL);
                let location = response
                    .headers()
                    .get(LOCATION)
                    .and_then(|value| value.to_str().ok())
                    .context(BAD_URL)?;
                url = asset_redirect(location)?;
                continue;
            }
            ensure!(response.status() == reqwest::StatusCode::OK, NETWORK);
            ensure!(
                response.content_length().is_none_or(|size| size <= limit)
                    && response
                        .headers()
                        .get(CONTENT_ENCODING)
                        .is_none_or(|encoding| encoding == "identity"),
                BAD_PACKAGE
            );
            return Ok(response);
        }
        bail!(BAD_URL)
    }

    async fn request(&self, client: &Client, url: &Url) -> Result<Response> {
        let request = client
            .get(url.clone())
            .header(ACCEPT_ENCODING, "identity")
            .build()
            .context(NETWORK)?;
        #[cfg(test)]
        if !self.live {
            let (expected, response) = self
                .responses
                .lock()
                .unwrap()
                .pop_front()
                .context("unexpected request")?;
            assert_eq!(request.url().as_str(), expected);
            return Ok(response);
        }
        client.execute(request).await.context(NETWORK)
    }

    async fn metadata(&self, url: &str, limit: u64, asset: bool) -> Result<Vec<u8>> {
        let mut response = self.get(url, limit, asset).await?;
        let mut bytes = Vec::new();
        while let Some(chunk) = response.chunk().await.context(NETWORK)? {
            ensure!(
                bytes.len() + chunk.len() <= limit as usize,
                "发布信息过大。"
            );
            bytes.extend_from_slice(&chunk);
        }
        Ok(bytes)
    }

    pub(super) async fn releases(&self, target: Target) -> Result<Vec<Release>> {
        timeout(Duration::from_secs(60), async {
            let mut releases = BTreeMap::<Version, Release>::new();
            let mut total = 0;
            let mut page = 1;
            loop {
                let url = format!("{RELEASES_API}&page={page}");
                let bytes = self.metadata(&url, MAX_PAGE, false).await?;
                total += bytes.len();
                ensure!(total <= MAX_CATALOG, "发布信息过大。");
                let rows: Vec<Value> = serde_json::from_slice(&bytes).context("更新列表无效。")?;
                ensure!(rows.len() <= 100, "更新列表无效。");
                for row in &rows {
                    if let Some((key, release)) = Release::parse(row, target)? {
                        ensure!(releases.insert(key, release).is_none(), "发布版本重复。");
                    }
                }
                if rows.len() < 100 {
                    break;
                }
                page += 1;
            }
            Ok(releases.into_values().rev().collect())
        })
        .await
        .context(NETWORK)?
    }

    pub(super) async fn verify(&self, release: &Release, key: &[u8]) -> Result<String> {
        let bytes = timeout(
            Duration::from_secs(30),
            self.metadata(&release.manifest_url(), MAX_SIGNATURE_FILE, true),
        )
        .await
        .context(NETWORK)??;
        release.verify(&bytes, key)
    }

    pub(super) async fn verify_installer(&self, release: &Release, key: &[u8]) -> Result<Release> {
        let bytes = timeout(
            Duration::from_secs(30),
            self.metadata(&release.install_manifest_url(), MAX_SIGNATURE_FILE, true),
        )
        .await
        .context(NETWORK)??;
        release.verify_installer(&bytes, key)
    }

    pub(super) async fn download(
        &self,
        release: &Release,
        cache: Cache,
        progress: impl Fn(u64),
    ) -> Result<PathBuf> {
        let existing = tokio::task::spawn_blocking({
            let cache = cache.clone();
            let release = release.clone();
            move || cache.reuse(&release)
        })
        .await??;
        if let Some(path) = existing {
            return Ok(path);
        }
        let total = release.archive.size;
        let (file, temp) = timeout(Duration::from_secs(600), async {
            let mut response = self.get(&release.archive_url(), total, true).await?;
            ensure!(
                response.content_length().is_none_or(|size| size == total),
                BAD_PACKAGE
            );
            let (mut file, temp) = cache.temporary()?;
            let mut received = 0;
            let mut hash = Sha256::new();
            let mut last_percent = 0;
            while let Some(chunk) = response.chunk().await.context(NETWORK)? {
                received += chunk.len() as u64;
                ensure!(received <= total, BAD_PACKAGE);
                hash.update(&chunk);
                file.write_all(&chunk).await.context("无法写入下载缓存。")?;
                let percent = 100 * received / total;
                if percent > last_percent {
                    last_percent = percent;
                    progress(received);
                }
            }
            ensure!(
                received == total && hex::encode(hash.finalize()) == release.archive.sha256,
                BAD_PACKAGE
            );
            file.flush().await?;
            file.sync_all().await?;
            Ok::<_, anyhow::Error>((file.into_std().await, temp))
        })
        .await
        .context(NETWORK)??;
        cache.publish(release, temp, file)
    }
}
