use anyhow::{Context, Result, ensure};
use bridge_transport::WslAccountChange;
use serde_json::{Value, json};
use url::Url;
use uuid::Uuid;
use zeroize::Zeroizing;

pub(super) fn valid_url(raw: &str) -> bool {
    if raw.len() > 2000
        || raw.contains(['?', '#', '\\', '@'])
        || raw.chars().any(|c| c.is_control() || c.is_whitespace())
    {
        return false;
    }
    let Ok(url) = Url::parse(raw) else {
        return false;
    };
    let Some(host) = url.host_str() else {
        return false;
    };
    url.username().is_empty()
        && url.password().is_none()
        && (url.scheme() == "https"
            || (url.scheme() == "http" && matches!(host, "localhost" | "127.0.0.1" | "[::1]")))
}

fn label(value: &str) -> Result<&str> {
    ensure!(
        !value.chars().any(char::is_control) && (1..=80).contains(&value.trim().chars().count())
    );
    Ok(value.trim())
}

fn index(rows: &[Value], id: &str) -> Result<usize> {
    rows.iter()
        .position(|row| row["id"] == id && row["kind"] == "api")
        .context("unknown WSL API account")
}

pub(super) fn apply(store: &mut Value, change: WslAccountChange) -> Result<()> {
    let active = store["activeId"].as_str().map(String::from);
    let rows = store["accounts"]
        .as_array_mut()
        .context("invalid accounts")?;
    match change {
        WslAccountChange::ImportCurrent { .. } | WslAccountChange::Switch { .. } => {
            anyhow::bail!("native account changes require the file transaction");
        }
        WslAccountChange::Rename { id, name } => {
            let position = index(rows, &id)?;
            rows[position]["name"] = json!(label(&name)?);
        }
        WslAccountChange::Delete { id } => {
            ensure!(active.as_ref() != Some(&id), "active account");
            let position = index(rows, &id)?;
            rows.remove(position);
        }
        WslAccountChange::SaveApi {
            id,
            name,
            model,
            base_url,
            api_key,
            auth_scheme,
        } => {
            let api_key = Zeroizing::new(api_key);
            let name = label(&name)?;
            ensure!(valid_url(&base_url) && matches!(auth_scheme.as_str(), "x-api-key" | "bearer"));
            ensure!(
                !model.trim().is_empty()
                    && model.chars().count() <= 200
                    && !model.chars().any(char::is_control)
            );
            ensure!(api_key.len() <= 8192 && !api_key.chars().any(char::is_control));
            let url = base_url.trim_end_matches('/');
            let row = if let Some(id) = id {
                ensure!(active.as_ref() != Some(&id), "active account");
                let position = index(rows, &id)?;
                let row = &mut rows[position];
                // A saved key can only be reused with its original destination.
                if api_key.is_empty() {
                    ensure!(
                        row["baseUrl"] == url
                            && row["key"].as_str().is_some_and(|key| !key.is_empty())
                    );
                }
                row
            } else {
                ensure!(rows.len() < 512 && !api_key.is_empty());
                rows.push(json!({"id":Uuid::new_v4().simple().to_string(), "kind":"api"}));
                rows.last_mut().context("missing new account")?
            };
            row["name"] = json!(name);
            row["baseUrl"] = json!(url);
            row["model"] = json!(model);
            row["authScheme"] = json!(auth_scheme);
            if !api_key.is_empty() {
                row["key"] = json!(api_key.as_str());
            }
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn active_target_protection_and_destination_changes_are_checked_in_the_helper() -> Result<()> {
        let mut store = json!({"version":1, "activeId":"existing", "accounts":[{"id":"existing", "kind":"api", "key":"fixture", "baseUrl":"https://example.invalid"}]});
        let edit = |url: &str| WslAccountChange::SaveApi {
            id: Some("existing".into()),
            name: "Edited".into(),
            model: "model".into(),
            base_url: url.into(),
            api_key: String::new(),
            auth_scheme: "bearer".into(),
        };
        assert!(apply(&mut store, edit("https://example.invalid")).is_err());
        assert!(
            apply(
                &mut store,
                WslAccountChange::Delete {
                    id: "existing".into()
                }
            )
            .is_err()
        );
        store["activeId"] = Value::Null;
        assert!(apply(&mut store, edit("https://other.invalid")).is_err());
        apply(&mut store, edit("https://example.invalid/"))?;
        assert_eq!(store["accounts"][0]["key"], "fixture");
        for value in [
            "https://secret@localhost",
            "https://api.example/?key=x",
            "http://example.invalid",
            "file:///tmp/key",
            "https://a\\b",
        ] {
            assert!(!valid_url(value));
        }
        for url in [
            "https://example.invalid/v1",
            "http://127.0.0.1:3425",
            "http://[::1]",
        ] {
            assert!(valid_url(url));
        }
        Ok(())
    }
}
