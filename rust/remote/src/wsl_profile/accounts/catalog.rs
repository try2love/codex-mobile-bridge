use super::{edit, open_directory, same_directory, snapshot, summaries};
use anyhow::{Context, Result, ensure};
use bridge_domain::WslProvider;
use bridge_model_catalog::{ApiCatalogRequest, fetch_models};
use bridge_transport::{WslAccounts, WslCatalog, WslSwitchBlocker};
use std::{fs::File, os::unix::fs::MetadataExt, path::Path};
use zeroize::{Zeroize, Zeroizing};

pub(super) async fn fetch(
    home: &File,
    directory: &Path,
    provider: WslProvider,
    id: &str,
    expected_revision: &str,
) -> Result<WslAccounts> {
    let (saved, revision) = snapshot(home, provider)?;
    ensure!(revision == expected_revision, "WSL account store changed");
    let uid = home.metadata()?.uid();
    let rows = summaries(&saved, home, uid, provider)?;
    let row = saved["accounts"]
        .as_array()
        .context("invalid accounts")?
        .iter()
        .find(|row| row["id"] == id && row["kind"] == "api")
        .context("unknown WSL account")?;
    let key = Zeroizing::new(super::text(row, "key", 8192)?);
    let url = row["baseUrl"].as_str().context("missing API address")?;
    ensure!(edit::valid_url(url));
    let mut request = ApiCatalogRequest {
        base_url: url.trim_end_matches('/').into(),
        bearer_token: None,
        headers: Vec::new(),
        query_params: Vec::new(),
    };
    if provider == WslProvider::Claude {
        if !url::Url::parse(&request.base_url)?.path().ends_with("/v1") {
            request.base_url.push_str("/v1");
        }
        request
            .headers
            .push(("anthropic-version".into(), "2023-06-01".into()));
        match row["authScheme"].as_str() {
            Some("x-api-key") => request.headers.push(("x-api-key".into(), key.to_string())),
            Some("bearer") => request.bearer_token = Some(key.to_string()),
            _ => anyhow::bail!("unknown Claude authentication"),
        }
    } else {
        request.bearer_token = Some(key.to_string());
    }
    ensure!(same_directory(
        &home.metadata()?,
        &open_directory(directory)?.metadata()?
    ));
    let result = fetch_models(&request).await;
    request.bearer_token.zeroize();
    for (_, value) in &mut request.headers {
        value.zeroize();
    }
    ensure!(same_directory(
        &home.metadata()?,
        &open_directory(directory)?.metadata()?
    ));
    let (_, current) = snapshot(home, provider)?;
    let catalog = if revision != current {
        WslCatalog::Changed
    } else {
        match result {
            Ok(models)
                if models.len() <= 10000
                    && !models.iter().any(|model| {
                        model.id.contains(key.as_str()) || model.name.contains(key.as_str())
                    }) =>
            {
                WslCatalog::Ready(models)
            }
            _ => WslCatalog::Unavailable,
        }
    };
    Ok(WslAccounts {
        revision: current,
        rows,
        identity: None,
        can_capture: false,
        switch_blocker: Some(WslSwitchBlocker::Unknown),
        restore_only: false,
        catalog: Some(catalog),
    })
}
