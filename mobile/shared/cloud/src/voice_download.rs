//! Streaming model downloads. Callers supply pinned metadata, never a page URL.
use anyhow::{Result, ensure};
use sha2::{Digest, Sha256};
use std::{fs, io::Write, path::Path, time::Duration};

pub(super) async fn fetch(
    tmp: &Path, url: &str, length: usize, digest: &str,
    allowed: fn(&url::Url) -> bool, progress: impl Fn(usize),
) -> Result<()> {
    use reqwest::redirect::Policy;
    ensure!(allowed(&url.parse()?));
    use rustls_platform_verifier::ConfigVerifierExt;
    let _ = rustls::crypto::aws_lc_rs::default_provider().install_default();
    let client = reqwest::Client::builder()
        .https_only(true)
        .tls_backend_preconfigured(rustls::ClientConfig::with_platform_verifier()?)
        .redirect(Policy::custom(move |p| {
            if p.previous().len() <= 5 && allowed(p.url()) { p.follow() } else { p.stop() }
        }))
        .connect_timeout(Duration::from_secs(15)).timeout(Duration::from_secs(900))
        .build()?;
    let mut response = client.get(url).send().await?;
    ensure!(response.status() == 200);
    ensure!(response.content_length().is_none_or(|n| n == length as u64));
    let mut options = fs::OpenOptions::new();
    #[cfg(unix)]
    { use std::os::unix::fs::OpenOptionsExt; options.mode(0o600); }
    let mut file = options.write(true).create_new(true).open(tmp)?;
    let mut hasher = Sha256::new();
    let mut size = 0;
    while let Some(chunk) = response.chunk().await? {
        ensure!(chunk.len() <= length - size);
        size += chunk.len();
        hasher.update(&chunk);
        file.write_all(&chunk)?;
        progress(size);
    }
    ensure!(size == length && format!("{:x}", hasher.finalize()) == digest);
    file.sync_all()?;
    Ok(())
}
