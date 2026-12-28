//! Build-only downloads. Never learn a checksum from the downloaded payload.
use anyhow::{Context, Result, bail, ensure};
use sha2::{Digest, Sha256};
use std::{
    fs,
    io::{Read, Write},
    path::Path,
    process::{Command, Stdio},
};

pub enum Response {
    Http(u16, Vec<u8>),
    Transport,
}
pub type Fetch<'a> = dyn Fn(&str, usize, u32) -> Result<Response> + 'a;

pub fn fetch(url: &str, max: usize, seconds: u32) -> Result<Response> {
    ensure!(url.starts_with("https://"), "expected HTTPS asset");
    let mut child = Command::new("curl")
        .args([
            "-q",
            "--silent",
            "--location",
            "--proto",
            "=https",
            "--proto-redir",
            "=https",
            "--max-time",
            &seconds.to_string(),
            "--user-agent",
            "Codex-Mobile-Bridge-build",
            "--write-out",
            "%{http_code}",
            "--url",
            url,
        ])
        .stdout(Stdio::piped())
        .spawn()?;
    let mut data = Vec::new();
    let read = child
        .stdout
        .take()
        .context("missing output")?
        .take(max as u64 + 4)
        .read_to_end(&mut data);
    if read.is_err() || data.len() > max + 3 {
        let _ = child.kill();
    }
    let status = child.wait()?;
    read?;
    ensure!(data.len() <= max + 3, "oversize asset");
    if !status.success() {
        return Ok(Response::Transport);
    }
    let suffix = data.len().checked_sub(3).context("missing HTTP status")?;
    let code = std::str::from_utf8(&data[suffix..])?.parse()?;
    data.truncate(suffix);
    Ok(Response::Http(code, data))
}
pub fn body(response: Response) -> Result<Vec<u8>> {
    match response {
        Response::Http(200..=299, data) => Ok(data),
        Response::Http(code, _) => bail!("asset HTTP {code}"),
        Response::Transport => bail!("asset transport failure"),
    }
}
pub fn checked(
    cache: &Path,
    url: &str,
    expected: &str,
    max: usize,
    download: &Fetch<'_>,
) -> Result<Vec<u8>> {
    let valid = |data: &[u8]| data.len() <= max && hex::encode(Sha256::digest(data)) == expected;
    ensure!(!cache.is_symlink(), "unexpected asset cache link");
    if cache.is_file() && cache.metadata()?.len() <= max as u64 {
        let data = fs::read(cache)?;
        if valid(&data) {
            return Ok(data);
        }
    }
    let data = body(download(url, max, 180)?)?;
    ensure!(valid(&data), "package SHA-256 mismatch");
    let mut temp = tempfile::NamedTempFile::new_in(cache.parent().context("invalid cache")?)?;
    temp.write_all(&data)?;
    temp.persist(cache)?;
    Ok(data)
}
pub fn version(s: &str) -> Result<()> {
    ensure!(
        !s.is_empty()
            && s.bytes()
                .all(|c| c.is_ascii_alphanumeric() || b".-+".contains(&c)),
        "invalid release tag"
    );
    Ok(())
}
#[cfg(test)]
pub fn fixture() -> Result<tempfile::TempDir> {
    let tmp = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../.tmp");
    fs::create_dir_all(&tmp)?;
    Ok(tempfile::tempdir_in(tmp)?)
}
