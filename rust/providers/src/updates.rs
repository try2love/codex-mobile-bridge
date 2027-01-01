//! Release identities are derived from the fixed repository, never from a client's URL.
use anyhow::{Result, bail, ensure};
use serde::{Deserialize, Serialize};
use serde_json::Value;

pub const RELEASES_API: &str =
    "https://api.github.com/repos/try2love/codex-mobile-bridge/releases?per_page=100";
pub const REPOSITORY: &str = "https://github.com/try2love/codex-mobile-bridge";
pub const MAX_METADATA: usize = 4 * 1024 * 1024;
pub const MAX_PACKAGE: u64 = 512 * 1024 * 1024;

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
pub enum Platform {
    Android,
    #[serde(rename = "iOS")]
    Ios,
    #[serde(rename = "HarmonyOS")]
    Harmony,
}

impl Platform {
    const ALL: [Self; 3] = [Self::Android, Self::Ios, Self::Harmony];

    fn suffix(self) -> &'static str {
        match self {
            Self::Android => "Android.apk",
            Self::Ios => "iOS-source.zip",
            Self::Harmony => "HarmonyOS-unsigned.hap",
        }
    }

    pub fn asset_name(self, version: &str) -> String {
        format!("Codex-Mobile-Bridge-{version}-{}", self.suffix())
    }

    pub fn asset_url(self, version: &str) -> String {
        format!(
            "{REPOSITORY}/releases/download/v{version}/{}",
            self.asset_name(version)
        )
    }
}

// Length before lexical order compares decimal components without integer overflow.
#[derive(Clone, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub struct Version([(usize, String); 3], u8, (usize, String));

fn component(raw: &str) -> Result<(usize, String)> {
    ensure!(
        !raw.is_empty()
            && (raw == "0" || !raw.starts_with('0'))
            && raw.bytes().all(|byte| byte.is_ascii_digit()),
        "更新版本无效"
    );
    Ok((raw.len(), raw.to_owned()))
}

impl Version {
    pub fn parse(raw: &str) -> Result<Self> {
        ensure!(raw.len() <= 80, "更新版本无效");
        let (base, channel, build) = match raw.split_once('-') {
            None => (raw, 4, "0"),
            Some((base, suffix)) => {
                let Some((channel, number)) = suffix.split_once('.') else {
                    bail!("更新版本无效")
                };
                let channel = match channel {
                    "alpha" => 0,
                    "beta" => 1,
                    "preview" => 2,
                    "rc" => 3,
                    _ => bail!("更新版本无效"),
                };
                (base, channel, number)
            }
        };
        let mut parts = base.split('.');
        let mut next = || component(parts.next().unwrap_or_default());
        let version = Self([next()?, next()?, next()?], channel, component(build)?);
        ensure!(parts.next().is_none(), "更新版本无效");
        Ok(version)
    }

    pub fn stable(&self) -> bool {
        self.1 == 4
    }
}

#[derive(Clone, Debug, Deserialize, Serialize, PartialEq, Eq)]
#[serde(deny_unknown_fields)]
pub struct Package {
    pub version: String,
    pub size: u64,
    pub sha256: String,
}

impl Package {
    pub fn validate(&self) -> Result<()> {
        Version::parse(&self.version)?;
        ensure!(
            (1..=MAX_PACKAGE).contains(&self.size)
                && self.sha256.len() == 64
                && self
                    .sha256
                    .bytes()
                    .all(|c| c.is_ascii_hexdigit() && !c.is_ascii_uppercase()),
            "发布信息已变化或缺少校验信息，请重新检查更新"
        );
        Ok(())
    }
}

#[derive(Clone, Debug, Serialize)]
pub struct Release {
    #[serde(flatten)]
    pub package: Package,
    pub notes: String,
    pub prerelease: bool,
    #[serde(skip)]
    platform: Platform,
    #[serde(skip)]
    key: Version,
}

#[derive(Default)]
pub struct Catalog(Vec<Release>);

impl Catalog {
    pub fn parse(bytes: &[u8]) -> Result<Self> {
        ensure!(bytes.len() <= MAX_METADATA, "GitHub 版本信息过大");
        let rows: Vec<Value> = serde_json::from_slice(bytes)?;
        let mut releases = Vec::new();
        for row in rows {
            if row["draft"] != false {
                continue;
            }
            let Some(version) = row["tag_name"]
                .as_str()
                .and_then(|tag| tag.strip_prefix('v'))
            else {
                continue;
            };
            let Ok(key) = Version::parse(version) else {
                continue;
            };
            let Some(assets) = row["assets"].as_array() else {
                continue;
            };
            for platform in Platform::ALL {
                let name = platform.asset_name(version);
                let url = platform.asset_url(version);
                let mut matching = assets
                    .iter()
                    .filter(|asset| asset["name"] == name && asset["browser_download_url"] == url);
                let Some(asset) = matching.next() else {
                    continue;
                };
                ensure!(matching.next().is_none(), "发布资产重复");
                // Preserve an invalid candidate so a broken newest release cannot silently
                // downgrade a manual update check to an older, valid one.
                let sha256 = asset["digest"]
                    .as_str()
                    .and_then(|digest| digest.strip_prefix("sha256:"))
                    .unwrap_or_default()
                    .to_ascii_lowercase();
                let package = Package {
                    version: version.to_owned(),
                    size: asset["size"].as_u64().unwrap_or_default(),
                    sha256,
                };
                releases.push(Release {
                    platform,
                    package,
                    notes: row["body"]
                        .as_str()
                        .unwrap_or_default()
                        .chars()
                        .take(12_000)
                        .collect(),
                    prerelease: row["prerelease"] != false || !key.stable(),
                    key: key.clone(),
                });
            }
        }
        Ok(Self(releases))
    }

    pub fn check_android(&self, current: &Version) -> Result<Option<&Release>> {
        let selected = self
            .0
            .iter()
            .filter(|row| {
                row.platform == Platform::Android
                    && row.key > *current
                    && (!current.stable() || !row.prerelease)
            })
            .max_by_key(|row| &row.key);
        if let Some(release) = selected {
            release.package.validate()?;
        }
        Ok(selected)
    }

    pub fn contains_android(&self, package: &Package) -> bool {
        package.validate().is_ok()
            && self
                .0
                .iter()
                .any(|row| row.platform == Platform::Android && row.package == *package)
    }

    pub fn announcements(&self, platform: Platform, current: &Version) -> Vec<&Release> {
        [false, true]
            .into_iter()
            .filter(|preview| !*preview || !current.stable())
            .filter_map(|preview| {
                self.0
                    .iter()
                    .filter(|row| {
                        row.platform == platform
                            && row.prerelease == preview
                            && row.key > *current
                            && row.package.validate().is_ok()
                    })
                    .max_by_key(|row| &row.key)
            })
            .collect()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn release(version: &str, platform: Platform) -> Value {
        json!({"tag_name":format!("v{version}"),"draft":false,"prerelease":false,"assets":[{
            "name":platform.asset_name(version),"browser_download_url":platform.asset_url(version),
            "size":42,"digest":format!("sha256:{}", "AB".repeat(32))
        }]})
    }

    #[test]
    fn version_order_is_numeric_and_stable_sorts_after_rc() -> Result<()> {
        let versions = [
            "2.1.9",
            "2.1.10-alpha.1",
            "2.1.10-beta.2",
            "2.1.10-preview.9",
            "2.1.10-preview.10",
            "2.1.10-rc.0",
            "2.1.10",
        ];
        for pair in versions.windows(2) {
            assert!(Version::parse(pair[0])? < Version::parse(pair[1])?);
        }
        for raw in [
            "2.1",
            "v2.0.0",
            "1.02.3",
            "2.0.0-dev.3",
            "2.0.0-beta.01",
            "1.2.3.4",
            "1.2.3-rc.1/",
        ] {
            assert!(Version::parse(raw).is_err(), "{raw}");
        }
        Ok(())
    }

    #[test]
    fn enforces_asset_origin_digest_platform_and_release_channel() -> Result<()> {
        let mut wrong = release("3.0.0", Platform::Android);
        wrong["assets"][0]["browser_download_url"] = json!("https://example.invalid/file.apk");
        let mut rows = vec![
            release("2.2.3", Platform::Android),
            release("2.3.0-preview.1", Platform::Android),
            release("2.3.1", Platform::Ios),
            release("2.3.2", Platform::Harmony),
            wrong,
        ];
        let catalog = Catalog::parse(&serde_json::to_vec(&rows)?)?;
        let current = Version::parse("2.2.2")?;
        let best = catalog.check_android(&current)?.unwrap();
        assert_eq!(best.package.version, "2.2.3");
        assert_eq!(best.package.sha256, "ab".repeat(32));
        assert!(catalog.contains_android(&best.package));
        assert!(
            !catalog.contains_android(&catalog.announcements(Platform::Ios, &current)[0].package)
        );
        assert_eq!(
            catalog
                .announcements(Platform::Android, &Version::parse("2.1.0-beta.1")?)
                .len(),
            2
        );
        rows[0]["assets"][0]["size"] = json!(true);
        assert!(
            Catalog::parse(&serde_json::to_vec(&rows)?)?
                .check_android(&current)
                .is_err()
        );
        Ok(())
    }
}
