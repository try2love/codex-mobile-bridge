//! Read only the official loopback launch announcement. Child output can include private data.
use anyhow::{Context, Result};
use std::{
    io::{BufRead, BufReader, Read},
    process::ChildStdout,
    time::Duration,
};
use tokio::sync::oneshot;
use zeroize::Zeroizing;

const INVALID: &str = "无法核验 Harness 官方 Web 启动信息";

pub fn entry(line: &str) -> Option<(u16, Zeroizing<String>)> {
    let address = line.trim_end().strip_prefix("dsh web: http://127.0.0.1:")?;
    let (number, token) = address.split_once("/?token=")?;
    let port: u16 = number.parse().ok()?;
    if port == 0
        || port.to_string() != number
        || !(20..=256).contains(&token.len())
        || !token
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'-' | b'_'))
    {
        return None;
    }
    Some((port, Zeroizing::new(token.to_owned())))
}

pub async fn announced(output: ChildStdout) -> Result<(u16, Zeroizing<String>)> {
    let (tx, rx) = oneshot::channel();
    std::thread::Builder::new()
        .name("harness-output".into())
        .spawn(move || {
            let mut reader = BufReader::new(output);
            let mut line = Zeroizing::new(Vec::new());
            loop {
                line.clear();
                let Ok(count) = reader.by_ref().take(16385).read_until(b'\n', &mut line) else {
                    return;
                };
                if count == 0 || count > 16384 {
                    return;
                }
                if let Some(address) = std::str::from_utf8(&line).ok().and_then(entry) {
                    let _ = tx.send(address);
                    break;
                }
            }
            drop(line);
            // Never forward arbitrary agent output to the console or a log.
            let _ = std::io::copy(&mut reader, &mut std::io::sink());
        })?;
    tokio::time::timeout(Duration::from_secs(120), rx)
        .await
        .context("Harness 启动超时")?
        .context(INVALID)
}
