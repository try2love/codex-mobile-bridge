//! The desktop owns local registrations. They do not create a native client or enable a service.
use crate::{
    client_inventory,
    verified_path::{directory_metadata, is_reparse, read_verified_file},
};
use anyhow::{Context, Result, ensure};
use bridge_platform::LocalDirectoryIdentity;
use bridge_storage::{ClientFamily, ClientProfile, Directory, HarnessConfigStore};
use serde::Deserialize;
use serde_json::{Value, json};
use std::{
    env, fs,
    path::{Path, PathBuf},
};

#[cfg(test)]
mod tests;

#[derive(Deserialize)]
#[serde(tag = "operation", rename_all = "lowercase", deny_unknown_fields)]
enum Request {
    List {},
    Scan {
        family: ClientFamily,
        kind: String,
    },
    Save {
        family: ClientFamily,
        kind: String,
        label: String,
        home: String,
    },
    Remove {
        family: ClientFamily,
        entry: String,
        confirmed: bool,
    },
}

#[derive(Clone)]
pub(super) struct ClientProfiles {
    pub directory: Directory,
    pub legacy: Option<PathBuf>,
    pub default_home: PathBuf,
    pub wsl_supported: bool,
}

pub(crate) struct ClaudeRoots {
    pub selectors: Vec<PathBuf>,
    pub third_party: Vec<PathBuf>,
}

impl ClientProfiles {
    fn entries(&self) -> Result<Vec<ClientProfile>> {
        self.directory.client_profiles(self.legacy.as_deref())
    }

    pub fn handle(&self, mut value: Value, _zcode_busy: bool) -> Result<Value> {
        #[cfg(any(target_os = "linux", target_os = "macos"))]
        if matches!(
            value["operation"].as_str(),
            Some("applications" | "set-application" | "scan-codex")
        ) {
            return client_inventory::unix_paths::handle(self, value);
        }
        #[cfg(windows)]
        if matches!(
            value["operation"].as_str(),
            Some("applications" | "set-application" | "scan-codex")
        ) {
            return client_inventory::paths::handle(
                &self.directory,
                self.legacy.as_deref(),
                value,
                _zcode_busy,
                bridge_platform::client_install_snapshot,
            );
        }
        #[cfg(windows)]
        if value["kind"] == "default-application" {
            return client_inventory::profiles(
                &self.directory,
                self.legacy.as_deref(),
                value,
                _zcode_busy,
                bridge_platform::client_install_snapshot,
            );
        }
        let fields = value.as_object_mut().context("独立配置管理请求无效")?;
        ensure!(
            fields.remove("action").as_ref().and_then(Value::as_str) == Some("client-profiles"),
            "客户端登记操作无效"
        );
        let request: Request = serde_json::from_value(value).context("独立配置管理请求无效")?;
        match request {
            Request::List {} => {
                let capabilities = [ClientFamily::Codex, ClientFamily::Claude, ClientFamily::Deepseek].map(|family| {
                    let supported = supported(family);
                    json!({"family":family,"kind":family.kind(),"supported":supported,
                        "wslSupported": self.wsl_supported && matches!(family, ClientFamily::Codex | ClientFamily::Claude),
                        "reason": if supported {""} else {"当前 Linux 尚未提供 Claude 原生桌面接入，不能新增可运行的独立配置"}})
                }).to_vec();
                #[cfg(windows)]
                let capabilities = {
                    let mut capabilities = capabilities;
                    let applications = client_inventory::profiles(
                        &self.directory,
                        self.legacy.as_deref(),
                        json!({"action":"client-profiles","operation":"list"}),
                        _zcode_busy,
                        bridge_platform::client_install_snapshot,
                    )?;
                    capabilities.extend_from_slice(
                        applications["capabilities"]
                            .as_array()
                            .context("客户端登记能力无效")?,
                    );
                    capabilities
                };
                Ok(
                    json!({"capabilities":capabilities,"instances":self.entries()?.iter().map(client_row).collect::<Vec<_>>() }),
                )
            }
            Request::Scan { family, kind } => {
                validate_kind(family, &kind)?;
                let candidates = if family == ClientFamily::Codex {
                    self.scan()?
                } else {
                    Vec::new()
                };
                Ok(json!({"candidates":candidates}))
            }
            Request::Save {
                family,
                kind,
                label,
                home,
            } => {
                validate_kind(family, &kind)?;
                ensure!(
                    !label.chars().any(char::is_control),
                    "接入名称不能包含控制字符"
                );
                let home = self.expand(&home)?;
                self.directory
                    .update_client_profiles(self.legacy.as_deref(), |entries| {
                        let claims = self.reserved()?;
                        let profile =
                            self.validate(family, &home, &claims, entries, None, label.trim())?;
                        let result = json!({"entry":profile.id,"instance":client_row(&profile)});
                        entries.push(profile);
                        Ok(result)
                    })
            }
            Request::Remove {
                family,
                entry,
                confirmed,
            } => {
                ensure!(confirmed, "请确认移除此客户端配置");
                self.directory
                    .update_client_profiles(self.legacy.as_deref(), |entries| {
                        let position = entries
                            .iter()
                            .position(|row| row.id == entry && row.family == family)
                            .context("接入实例未登记")?;
                        #[cfg(windows)]
                        if family == ClientFamily::Codex {
                            self.check_codex_detach(&entry, &entries[position].home)?;
                        }
                        entries.remove(position);
                        Ok(json!({"removed":entry}))
                    })
            }
        }
    }

    fn user_home(&self) -> Result<&Path> {
        self.default_home.parent().context("无法确定默认用户目录")
    }

    fn expand(&self, value: &str) -> Result<PathBuf> {
        ensure!(!value.chars().any(char::is_control), "目录包含无效字符");
        let path = Path::new(value.trim());
        let path = match path.strip_prefix("~") {
            Ok(relative) => self.user_home()?.join(relative),
            Err(_) => path.to_owned(),
        };
        validate_path(&path)?;
        Ok(path)
    }

    fn codex_home(&self) -> Result<PathBuf> {
        if self.directory.configured() {
            Ok(self.directory.read()?.codex_home)
        } else {
            Ok(self.default_home.clone())
        }
    }

    pub(crate) fn account_home(&self, entry: &str) -> Result<LocalDirectoryIdentity> {
        let home = if entry == "desktop" {
            self.codex_home()?
        } else {
            self.resolve_codex(entry)?.home
        };
        directory_identity(&home).context("无法核验本机 Codex 配置目录")
    }

    #[cfg(windows)]
    pub(crate) fn saved_codex_accounts(&self) -> Result<LocalDirectoryIdentity> {
        let home = self.account_home("desktop")?;
        ensure!(
            home == directory_identity(&self.default_home)?,
            "旧档案仅用于默认 Codex 目录"
        );
        let legacy = self.legacy.as_ref().context("旧账号目录不可用")?;
        let root = directory_identity(legacy)?;
        ensure!(
            !overlaps(
                &path_key(Path::new(&home.canonical_path)),
                &path_key(Path::new(&root.canonical_path))
            ),
            "旧账号目录与 Codex 目录重叠"
        );
        directory_identity(&legacy.join("accounts"))
    }

    pub(crate) fn account_source(
        &self,
        home: &LocalDirectoryIdentity,
        source: &str,
    ) -> Result<LocalDirectoryIdentity> {
        if source.is_empty() {
            return Ok(home.clone());
        }
        let source = directory_identity(&self.expand(source)?)?;
        if source == *home {
            return Ok(source);
        }
        let path = path_key(Path::new(&source.canonical_path));
        let mut reserved = self.reserved()?;
        for entry in self.entries()? {
            ensure!(
                entry.object_id != source.object_id,
                "请从已登记的接入扫描该配置"
            );
            reserved.extend(profile_roots(entry.family, &entry.home));
        }
        ensure!(
            !reserved.iter().any(|root| overlaps(root, &path)),
            "扫描来源与其他接入或本机资料目录重叠"
        );
        Ok(source)
    }

    fn ui_data(&self) -> Result<PathBuf> {
        let user = self.user_home()?;
        #[cfg(windows)]
        let ui = env::var_os("APPDATA")
            .map(PathBuf::from)
            .unwrap_or_else(|| user.join("AppData/Roaming"));
        #[cfg(target_os = "macos")]
        let ui = user.join("Library/Application Support");
        #[cfg(not(any(windows, target_os = "macos")))]
        let ui = env::var_os("XDG_CONFIG_HOME")
            .map(PathBuf::from)
            .unwrap_or_else(|| user.join(".config"));
        Ok(ui)
    }

    fn default_claude_roots(&self) -> Result<ClaudeRoots> {
        let ui = self.ui_data()?;
        #[cfg(windows)]
        {
            let local = env::var_os("LOCALAPPDATA")
                .map(PathBuf::from)
                .unwrap_or(self.user_home()?.join("AppData/Local"));
            let third_party = vec![local.join("Claude-3p"), ui.join("Claude-3p")];
            let mut selectors = vec![
                local.join("Claude-Data"),
                local.join("Packages/Claude_pzs8sxrjxfjjc/LocalCache/Roaming/Claude"),
                ui.join("Claude"),
            ];
            selectors.extend(third_party.iter().cloned());
            Ok(ClaudeRoots {
                selectors,
                third_party,
            })
        }
        #[cfg(not(windows))]
        Ok(ClaudeRoots {
            selectors: vec![ui.join("Claude")],
            third_party: vec![ui.join("Claude-3p")],
        })
    }

    #[cfg(windows)]
    pub(crate) fn deepseek_home(&self, entry: Option<&str>) -> Result<PathBuf> {
        if let Some(entry) = entry.filter(|entry| *entry != "deepseek") {
            return Ok(self.resolve(ClientFamily::Deepseek, entry)?.home);
        }
        ensure!(
            env::var_os("DEEPSEEK_API_KEY").is_none_or(|key| key.is_empty()),
            "Harness API 由启动环境指定"
        );
        let settings = client_inventory::legacy_settings(self.legacy.as_deref())?;
        let discovered = &settings["discovered"]["deepseek"];
        let mut home = None;
        for value in [&settings["deepseekHome"], &discovered["dataDirectory"]] {
            if value.is_null() || value == "" {
                continue;
            }
            let path = self.expand(value.as_str().context("Harness 目录配置无效")?)?;
            ensure!(
                home.as_deref()
                    .is_none_or(|previous| path_key(previous) == path_key(&path)),
                "Harness 默认目录不明确"
            );
            home = Some(path);
        }
        let home = match home {
            Some(path) => path,
            None => match env::var_os("DSH_HOME").filter(|value| !value.is_empty()) {
                Some(path) => self.expand(path.to_str().context("Harness 目录编码无效")?)?,
                None => self.user_home()?.join(".dsh"),
            },
        };
        let home = PathBuf::from(directory_identity(&home)?.canonical_path);
        check_default_home(&self.directory, self.legacy.as_deref(), &home)?;
        let protected = [
            self.directory.root().to_owned(),
            self.codex_home()?,
            self.user_home()?.join(".claude"),
        ];
        for other in protected.iter().chain(&self.legacy) {
            ensure!(
                !overlaps(&path_key(&home), &path_key(other)),
                "Harness 默认目录与其他资料目录重叠"
            );
        }
        Ok(home)
    }

    pub(crate) fn claude_roots(&self, entry: Option<&str>) -> Result<ClaudeRoots> {
        if let Some(entry) = entry.filter(|entry| *entry != "claude") {
            let profile = self.resolve(ClientFamily::Claude, entry)?;
            #[cfg(windows)]
            let third_party = profile.home.join("windows-local/Claude-3p");
            #[cfg(not(windows))]
            let third_party = profile_roots(profile.family, &profile.home)
                .pop()
                .context("Claude 配置目录无效")?;
            return Ok(ClaudeRoots {
                selectors: vec![profile.home],
                third_party: vec![third_party],
            });
        }
        let settings = client_inventory::legacy_settings(self.legacy.as_deref())?;
        let discovered = &settings["discovered"]["claude"];
        ensure!(
            discovered["dataDirectoryExplicit"] != true,
            "请先登记独立 Claude 配置目录"
        );
        let roots = self.default_claude_roots()?;
        if let Some(data) = discovered["dataDirectory"]
            .as_str()
            .filter(|s| !s.is_empty())
        {
            let selected = path_key(Path::new(data));
            ensure!(
                roots
                    .selectors
                    .iter()
                    .chain(&roots.third_party)
                    .any(|p| path_key(p) == selected),
                "请先登记独立 Claude 配置目录"
            );
        }
        for path in roots.selectors.iter().chain(&roots.third_party) {
            validate_path(path)?;
        }
        Ok(roots)
    }

    fn reserved(&self) -> Result<Vec<PathBuf>> {
        self.reserved_for(None)
    }

    #[cfg(windows)]
    pub(crate) fn check_harness_home(&self, home: &Path) -> Result<()> {
        check_default_home(&self.directory, self.legacy.as_deref(), home)?;
        let key = canonical_claim(home).context("Harness 数据目录无效")?;
        ensure!(
            !self
                .reserved_for(Some(&key))?
                .iter()
                .any(|root| overlaps(root, &key)),
            "请为 Harness 官方 Web 选择独立的数据目录"
        );
        Ok(())
    }

    fn reserved_for(&self, web_home: Option<&Path>) -> Result<Vec<PathBuf>> {
        let user = self.user_home()?;
        let mut paths = vec![
            self.default_home.clone(),
            self.codex_home()?,
            user.join(".claude"),
            user.join(".dsh"),
        ];
        if web_home.is_none_or(|home| {
            canonical_claim(&self.directory.root().join("harness-home")).as_deref() != Some(home)
        }) {
            paths.push(self.directory.root().to_owned());
        }
        if let Some(home) = crate::desktop::dsh::bound_home(&self.directory)? {
            paths.push(home);
        }
        paths.extend(self.legacy.iter().cloned());
        paths.extend(
            ["CLAUDE_CONFIG_DIR", "DSH_HOME", "CODEX_HOME"]
                .into_iter()
                .filter_map(env::var_os)
                .map(PathBuf::from),
        );
        if web_home.is_none() {
            let harness = HarnessConfigStore::new(&self.directory).load()?;
            paths.push(PathBuf::from(harness.home));
        }
        let ui = self.ui_data()?;
        let claude = self.default_claude_roots()?;
        paths.extend(claude.selectors);
        paths.extend(claude.third_party);
        paths.extend(["@deepseek-ai/dsh-desktop", "DSH Desktop", "DSH"].map(|name| ui.join(name)));
        let settings = client_inventory::legacy_settings(self.legacy.as_deref())?;
        for family in ["claude", "deepseek", "codex", "zcode", "antigravity"] {
            let discovered = &settings["discovered"][family];
            if let Some(data) = discovered["dataDirectory"]
                .as_str()
                .filter(|p| !p.is_empty())
            {
                paths.push(PathBuf::from(data));
                if family == "claude" {
                    let base = data.strip_suffix("-3p").unwrap_or(data);
                    paths.push(PathBuf::from(base));
                    paths.push(PathBuf::from(format!("{base}-3p")));
                }
            }
            if let Some(parent) = discovered["executable"]
                .as_str()
                .and_then(|s| Path::new(s).parent())
            {
                paths.push(parent.to_owned());
            }
        }
        if let Some(home) = settings["deepseekHome"].as_str() {
            paths.push(PathBuf::from(home));
        }
        let mut claims = Vec::new();
        for path in paths.iter().filter(|path| path.is_absolute()) {
            claims.push(path_key(path));
            // The environment may use a Windows short path for a parent of a
            // directory which the native application has not created yet.
            if let Some(canonical) = canonical_claim(path) {
                claims.push(canonical);
            }
        }
        claims.sort();
        claims.dedup();
        Ok(claims)
    }

    #[cfg(windows)]
    pub(super) fn check_wsl_mapping(&self, distribution: &str, mapped: &str) -> Result<()> {
        ensure!(
            mapped.len() <= 32768 && !mapped.chars().any(char::is_control),
            "WSL 目录映射无效"
        );
        let key = path_key(Path::new(mapped));
        let path = if key.starts_with(format!(r"\\wsl.localhost\{distribution}").to_lowercase())
            || key.starts_with(format!(r"\\wsl$\{distribution}").to_lowercase())
        {
            // Never stat UNC paths. Even metadata access may start a distribution.
            key
        } else {
            validate_path(&key)?;
            path_key(Path::new(&directory_identity(&key)?.canonical_path))
        };
        let normalize = |path: &Path| {
            PathBuf::from(
                path.to_string_lossy()
                    .replacen(r"\\wsl$\", r"\\wsl.localhost\", 1),
            )
        };
        let path = normalize(&path);
        let mut claims = self.reserved()?;
        claims.extend(
            self.entries()?
                .iter()
                .flat_map(|entry| profile_roots(entry.family, &entry.home)),
        );
        ensure!(
            !claims
                .iter()
                .any(|claim| overlaps(&path, &normalize(claim))),
            "所选 WSL 配置目录与本机接入或资料重叠"
        );
        Ok(())
    }

    fn validate(
        &self,
        family: ClientFamily,
        path: &Path,
        reserved: &[PathBuf],
        entries: &[ClientProfile],
        expected: Option<&ClientProfile>,
        label: &str,
    ) -> Result<ClientProfile> {
        validate_path(path)?;
        let identity = directory_identity(path).context("请选择已有的本机配置目录")?;
        let home = PathBuf::from(&identity.canonical_path);
        let id = family.registration_id(&home)?;
        if let Some(previous) = expected {
            ensure!(
                previous.id == id && matches_directory(&previous.object_id, &identity),
                "独立配置目录身份已变化，请重新配置"
            );
        }
        let roots = profile_roots(family, &home);
        for root in &roots {
            ensure!(
                !reserved.iter().any(|p| overlaps(root, p)),
                "所选目录与默认接入或网关资料重叠，不能重复添加或共享账号目录"
            );
            for other in entries {
                if expected.is_some_and(|row| row.id == other.id) {
                    continue;
                }
                ensure!(
                    other.object_id != identity.object_id
                        && !profile_roots(other.family, &other.home)
                            .iter()
                            .any(|p| overlaps(root, p)),
                    "所选目录与已登记接入重叠，请使用已有入口"
                );
            }
        }
        match family {
            ClientFamily::Codex => self.check_codex(&identity)?,
            ClientFamily::Claude => {
                check_child(&home.join("claude-code-config"))?;
                #[cfg(windows)]
                for name in ["windows-local", "windows-roaming"] {
                    let base = home.join(name);
                    check_child(&base)?;
                    check_child(&base.join("Claude-3p"))?;
                }
                #[cfg(unix)]
                if let Some(third_party) = roots.get(1) {
                    check_child(third_party)?;
                }
            }
            ClientFamily::Deepseek => check_child(&home.join("desktop-user-data"))?,
        }
        ensure!(
            directory_identity(&home)? == identity,
            "配置目录在核验期间发生变化"
        );
        Ok(ClientProfile {
            id,
            family,
            label: label.into(),
            home,
            object_id: identity.object_id,
        })
    }

    fn check_codex(&self, identity: &LocalDirectoryIdentity) -> Result<()> {
        let home = Path::new(&identity.canonical_path);
        let config = read_verified_file(
            &home.join("config.toml"),
            Some(identity),
            1024 * 1024,
            "Codex 配置",
        )?;
        if let Some(bytes) = config {
            if let Some(sqlite) = bridge_codex::Codex::configured_sqlite_home(&bytes)? {
                ensure!(
                    directory_identity(&self.expand(&sqlite)?)? == *identity,
                    "此配置的 sqlite_home 位于其他目录，暂不支持独立接入"
                );
            }
            return Ok(());
        }
        for name in ["sessions", "auth.json", "app-server-control"] {
            if let Some(metadata) = directory_metadata(&home.join(name))? {
                ensure!(!is_reparse(&metadata), "独立配置不能使用链接");
                if (name == "auth.json" && metadata.is_file())
                    || (name != "auth.json" && metadata.is_dir())
                {
                    return Ok(());
                }
            }
        }
        anyhow::bail!("所选文件夹不是已有的 Codex 配置目录")
    }

    fn scan(&self) -> Result<Vec<Value>> {
        let entries = self.entries()?;
        let reserved = self.reserved()?;
        let mut parents = vec![self.user_home()?.to_owned()];
        if let Some(parent) = self.codex_home()?.parent()
            && !parents.contains(&parent.to_owned())
        {
            parents.push(parent.to_owned());
        }
        let mut candidates = Vec::new();
        for parent in parents {
            if validate_path(&parent).is_err() || directory_identity(&parent).is_err() {
                continue;
            }
            let Ok(children) = fs::read_dir(parent) else {
                continue;
            };
            let mut paths = children
                .flatten()
                .filter(|child| child.file_name().to_string_lossy().starts_with(".codex"))
                .take(256)
                .map(|child| child.path())
                .collect::<Vec<_>>();
            paths.sort();
            for path in paths {
                let label = format!(
                    "Codex · {}",
                    path.file_name().unwrap_or_default().to_string_lossy()
                );
                if label.chars().count() > 80 {
                    continue;
                }
                if let Ok(row) = self.validate(
                    ClientFamily::Codex,
                    &path,
                    &reserved,
                    &entries,
                    None,
                    &label,
                ) && !candidates.iter().any(|other: &Value| other["id"] == row.id)
                {
                    candidates.push(json!({"id":row.id,"family":row.family,"kind":row.family.kind(),"label":row.label,"home":row.home}));
                }
            }
        }
        Ok(candidates)
    }

    pub fn resolve_codex(&self, entry: &str) -> Result<ClientProfile> {
        self.resolve(ClientFamily::Codex, entry)
    }

    pub fn resolve(&self, family: ClientFamily, entry: &str) -> Result<ClientProfile> {
        let entries = self.entries()?;
        let selected = entries
            .iter()
            .find(|r| r.id == entry && r.family == family)
            .context("客户端接入实例未登记")?;
        self.validate(
            selected.family,
            &selected.home,
            &self.reserved()?,
            &entries,
            Some(selected),
            &selected.label,
        )
    }
}

fn supported(family: ClientFamily) -> bool {
    !(cfg!(target_os = "linux") && family == ClientFamily::Claude)
}

fn matches_directory(expected: &str, actual: &LocalDirectoryIdentity) -> bool {
    #[cfg(windows)]
    if actual.object_id != expected
        && let Ok((volume, index)) =
            bridge_platform::windows_directory_file_id(Path::new(&actual.canonical_path))
    {
        return expected == format!("windows:{volume:08x}:{index:016x}");
    }
    actual.object_id == expected
}

fn check_child(path: &Path) -> Result<()> {
    if let Some(metadata) = directory_metadata(path)? {
        ensure!(
            metadata.is_dir() && !is_reparse(&metadata),
            "独立配置子目录无效"
        );
    }
    Ok(())
}

pub(super) fn check_default_home(
    directory: &Directory,
    legacy: Option<&Path>,
    home: &Path,
) -> Result<()> {
    let entries = directory.client_profiles(legacy)?;
    if entries.is_empty() {
        return Ok(());
    }
    let key = path_key(home);
    validate_path(&key)?;
    let canonical = canonical_claim(home);
    for entry in entries {
        for root in profile_roots(entry.family, &entry.home) {
            ensure!(
                !overlaps(&key, &root) && !canonical.as_ref().is_some_and(|p| overlaps(p, &root)),
                "所选默认目录与已登记接入重叠"
            );
        }
    }
    Ok(())
}

fn validate_kind(family: ClientFamily, kind: &str) -> Result<()> {
    ensure!(
        family.kind() == kind && supported(family),
        "此平台尚未提供已验证的独立配置方式"
    );
    Ok(())
}

fn validate_path(path: &Path) -> Result<()> {
    let raw = path.to_str().context("配置目录编码无效")?;
    ensure!(
        path.is_absolute() && !raw.starts_with("//") && !raw.starts_with('\\'),
        "请选择本机绝对路径"
    );
    ensure!(
        raw.len() <= 32768
            && !raw.chars().any(char::is_control)
            && !raw
                .split(['/', '\\'])
                .any(|part| matches!(part, "." | "..")),
        "配置目录路径无效"
    );
    Ok(())
}

pub(crate) use crate::verified_path::directory_identity;

fn path_key(path: &Path) -> PathBuf {
    #[cfg(windows)]
    {
        let text = path.to_string_lossy().replace('/', "\\");
        PathBuf::from(text.trim_start_matches(r"\\?\").to_lowercase())
    }
    #[cfg(not(windows))]
    {
        path.to_owned()
    }
}

fn canonical_claim(path: &Path) -> Option<PathBuf> {
    #[cfg(windows)]
    let path = Path::new(path.to_str()?.trim_start_matches(r"\\?\"));
    validate_path(path).ok()?;
    let mut current = path;
    while directory_metadata(current).ok()?.is_none() {
        current = current.parent()?;
    }
    let canonical = current.canonicalize().ok()?;
    Some(path_key(&canonical.join(path.strip_prefix(current).ok()?)))
}

fn profile_roots(family: ClientFamily, home: &Path) -> Vec<PathBuf> {
    let mut roots = vec![path_key(home)];
    // Windows third-party profiles are children of the selected root.
    if cfg!(unix)
        && family == ClientFamily::Claude
        && !home.as_os_str().to_string_lossy().ends_with("-3p")
    {
        let mut third_party = home.as_os_str().to_owned();
        third_party.push("-3p");
        roots.push(PathBuf::from(third_party));
    }
    roots
}

fn overlaps(a: &Path, b: &Path) -> bool {
    a.starts_with(b) || b.starts_with(a)
}

pub(super) fn client_row(row: &ClientProfile) -> Value {
    json!({
        "id":row.id,"entry":row.id,"family":row.family,"kind":row.family.kind(),"icon":row.family,"name":row.label,"label":row.label,
        "configured":true,"selectable":false,"enabled":false,"running":false,"connected":false,
        "setupStatus":"registered","connectionState":"idle","description":"独立配置已保存，尚未接入原应用",
        "capabilities":{"remove":true,"accounts":matches!(row.family, ClientFamily::Claude | ClientFamily::Deepseek),"management":false,"create":false}
    })
}
