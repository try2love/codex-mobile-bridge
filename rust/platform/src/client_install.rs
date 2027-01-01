use serde::Serialize;
use std::io;

#[cfg(windows)]
mod applications;
#[cfg(windows)]
pub use applications::{DefaultApplication, identify_default_application, local_application_path};
#[cfg(windows)]
mod msix;

#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ClientInstallSnapshot {
    pub available: bool,
    pub clients: Vec<ClientInstallProvider>,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ClientInstallProvider {
    pub id: ClientInstallId,
    pub name: &'static str,
    pub installed: bool,
    pub executables: Vec<String>,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "lowercase")]
pub enum ClientInstallId {
    Codex,
    Claude,
    Deepseek,
    Zcode,
    Antigravity,
}

impl ClientInstallSnapshot {
    pub fn unavailable() -> Self {
        Self {
            available: false,
            clients: Vec::new(),
        }
    }
}

#[cfg(windows)]
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct WindowsClientInstallRoots {
    pub local_app_data: Option<std::path::PathBuf>,
    pub program_files: Option<std::path::PathBuf>,
    pub program_files_x86: Option<std::path::PathBuf>,
}

#[cfg(windows)]
impl WindowsClientInstallRoots {
    fn from_environment() -> Self {
        use std::env;

        Self {
            local_app_data: env::var_os("LOCALAPPDATA").map(Into::into),
            program_files: env::var_os("ProgramFiles").map(Into::into),
            program_files_x86: env::var_os("ProgramFiles(x86)").map(Into::into),
        }
    }
}

#[cfg(windows)]
pub fn client_install_snapshot() -> io::Result<ClientInstallSnapshot> {
    let home = std::env::var_os("ANTIGRAVITY_HOME")
        .filter(|path| !path.is_empty())
        .or_else(|| std::env::var_os("USERPROFILE"))
        .map(std::path::PathBuf::from);
    let mut snapshot = scan_windows(
        &WindowsClientInstallRoots::from_environment(),
        home.as_deref(),
    )?;
    for row in &mut snapshot.clients {
        let (family, executables): (_, &[&str]) = match row.id {
            ClientInstallId::Codex => (msix::CODEX, msix::CODEX_GUI),
            ClientInstallId::Claude => (msix::CLAUDE, &["Claude.exe"]),
            _ => continue,
        };
        let Ok(roots) = msix::roots(family) else {
            continue;
        };
        for root in roots {
            if let Ok(Some(gui)) = msix::gui(&root, executables) {
                row.executables.push(gui.to_string_lossy().into_owned());
            }
        }
        row.executables.sort();
        row.executables.dedup();
        row.installed = !row.executables.is_empty();
    }
    Ok(snapshot)
}

#[cfg(windows)]
pub fn registered_codex_runtime() -> Option<std::path::PathBuf> {
    msix::codex_runtime(&msix::roots(msix::CODEX).ok()?)
}

#[cfg(windows)]
pub(crate) fn bundled_codex_runtime(
    app: &std::path::Path,
) -> io::Result<Option<std::path::PathBuf>> {
    safe_file_under(app, "resources/codex.exe".into())
}

#[cfg(windows)]
pub(crate) fn hosted_image_directory(
    image: &std::path::Path,
) -> anyhow::Result<crate::LocalDirectoryIdentity> {
    use anyhow::Context;

    let parent = image.parent().context("Hosted 程序缺少父目录")?;
    if image.file_name().is_some_and(|name| {
        msix::CODEX_GUI
            .iter()
            .any(|candidate| name.eq_ignore_ascii_case(candidate))
    }) {
        for package in msix::roots(msix::CODEX)? {
            if image.starts_with(&package) {
                return msix::codex_image_directory(&package, image);
            }
        }
    }
    crate::verified_path::directory_identity(parent)
}

#[cfg(not(windows))]
pub fn client_install_snapshot() -> io::Result<ClientInstallSnapshot> {
    Ok(ClientInstallSnapshot::unavailable())
}

#[cfg(windows)]
pub fn scan_windows_client_install_snapshot(
    roots: &WindowsClientInstallRoots,
) -> io::Result<ClientInstallSnapshot> {
    scan_windows(roots, None)
}

#[cfg(windows)]
fn scan_windows(
    roots: &WindowsClientInstallRoots,
    antigravity_home: Option<&std::path::Path>,
) -> io::Result<ClientInstallSnapshot> {
    use std::collections::BTreeSet;

    let local_app_data_root = roots
        .local_app_data
        .as_deref()
        .map(safe_root)
        .transpose()?
        .flatten();
    let mut search_roots = Vec::new();
    if let Some(local_app_data) = &local_app_data_root {
        search_roots.push(local_app_data.join("Programs"));
        search_roots.push(local_app_data.clone());
    }
    search_roots.extend(roots.program_files.iter().cloned());
    search_roots.extend(roots.program_files_x86.iter().cloned());

    let mut canonical_roots = BTreeSet::new();
    let mut safe_roots = Vec::new();
    for root in search_roots {
        let Some(canonical) = safe_root(&root)? else {
            continue;
        };
        if canonical_roots.insert(canonical.clone()) {
            safe_roots.push(canonical);
        }
    }

    let mut codex = BTreeSet::new();
    let mut claude = BTreeSet::new();
    let mut deepseek = BTreeSet::new();
    let mut zcode = BTreeSet::new();
    for root in &safe_roots {
        for (folder, executable) in [("Codex", "Codex.exe"), ("ChatGPT", "ChatGPT.exe")] {
            if let Some(path) =
                safe_file_under(root, std::path::Path::new(folder).join(executable))?
            {
                codex.insert(path);
            }
        }

        if let Some(path) =
            safe_file_under(root, std::path::Path::new("Claude").join("Claude.exe"))?
        {
            claude.insert(path);
        }

        for (folder, executable) in [
            ("DSH Desktop", "DSH Desktop.exe"),
            ("DeepSeek Harness", "DeepSeek Harness.exe"),
            ("DeepSeekHarness", "DeepSeekHarness.exe"),
            ("deepseek-harness", "deepseek-harness.exe"),
        ] {
            if let Some(path) =
                safe_file_under(root, std::path::Path::new(folder).join(executable))?
            {
                deepseek.insert(path);
            }
        }

        for folder in ["ZCode", "ZCode Desktop", "Z.ai/ZCode"] {
            if let Some(path) =
                safe_file_under(root, std::path::Path::new(folder).join("ZCode.exe"))?
            {
                zcode.insert(path);
            }
        }
    }

    if let Some(local_app_data) = local_app_data_root.as_deref()
        && let Some(claude_root) =
            safe_directory_under(local_app_data, std::path::Path::new("Claude"))?
    {
        let mut version_directories = Vec::new();
        for entry in std::fs::read_dir(&claude_root)? {
            let entry = entry?;
            let name = entry.file_name();
            if name.to_string_lossy().starts_with("app-") {
                version_directories.push(name);
            }
        }
        version_directories.sort();
        version_directories.truncate(64);
        for version_directory in version_directories {
            if let Some(path) = safe_file_under(
                &claude_root,
                std::path::Path::new(&version_directory).join("Claude.exe"),
            )? {
                claude.insert(path);
            }
        }
    }

    Ok(ClientInstallSnapshot {
        available: true,
        clients: vec![
            provider(ClientInstallId::Codex, "Codex", codex),
            provider(ClientInstallId::Claude, "Claude Desktop", claude),
            provider(ClientInstallId::Deepseek, "DeepSeek Harness", deepseek),
            provider(ClientInstallId::Zcode, "ZCode", zcode),
            provider(
                ClientInstallId::Antigravity,
                "Antigravity",
                applications::discover_antigravity(&safe_roots, antigravity_home),
            ),
        ],
    })
}

#[cfg(windows)]
fn provider(
    id: ClientInstallId,
    name: &'static str,
    executables: std::collections::BTreeSet<std::path::PathBuf>,
) -> ClientInstallProvider {
    let executables = executables
        .into_iter()
        .map(|path| path.to_string_lossy().into_owned())
        .collect::<Vec<_>>();
    ClientInstallProvider {
        id,
        name,
        installed: !executables.is_empty(),
        executables,
    }
}

#[cfg(windows)]
fn safe_root(path: &std::path::Path) -> io::Result<Option<std::path::PathBuf>> {
    use std::path::{Component, Prefix};

    if !path.is_absolute()
        || path
            .components()
            .any(|component| matches!(component, Component::CurDir | Component::ParentDir))
        || !matches!(
            path.components().next(),
            Some(Component::Prefix(prefix))
                if matches!(prefix.kind(), Prefix::Disk(_) | Prefix::VerbatimDisk(_))
        )
    {
        return Err(io::Error::new(
            io::ErrorKind::InvalidInput,
            "client installation root must be an absolute local path",
        ));
    }
    let metadata = match std::fs::symlink_metadata(path) {
        Ok(metadata) => metadata,
        Err(error) if error.kind() == io::ErrorKind::NotFound => return Ok(None),
        Err(error) => return Err(error),
    };
    if !metadata.is_dir() || has_reparse_component(path)? {
        return Ok(None);
    }
    let canonical = path.canonicalize()?;
    if has_reparse_component(path)? {
        return Ok(None);
    }
    Ok(Some(canonical))
}

#[cfg(windows)]
fn safe_directory_under(
    root: &std::path::Path,
    relative: &std::path::Path,
) -> io::Result<Option<std::path::PathBuf>> {
    let candidate = root.join(relative);
    let metadata = match std::fs::symlink_metadata(&candidate) {
        Ok(metadata) => metadata,
        Err(error) if error.kind() == io::ErrorKind::NotFound => return Ok(None),
        Err(error) => return Err(error),
    };
    if !metadata.is_dir() || has_reparse_component(&candidate)? {
        return Ok(None);
    }
    let canonical = candidate.canonicalize()?;
    if has_reparse_component(&candidate)? || !canonical.starts_with(root) {
        return Ok(None);
    }
    Ok(Some(canonical))
}

#[cfg(windows)]
fn safe_file_under(
    root: &std::path::Path,
    relative: std::path::PathBuf,
) -> io::Result<Option<std::path::PathBuf>> {
    let candidate = root.join(relative);
    let metadata = match std::fs::symlink_metadata(&candidate) {
        Ok(metadata) => metadata,
        Err(error) if error.kind() == io::ErrorKind::NotFound => return Ok(None),
        Err(error) => return Err(error),
    };
    if !metadata.is_file() || has_reparse_component(&candidate)? {
        return Ok(None);
    }
    let canonical = candidate.canonicalize()?;
    if has_reparse_component(&candidate)? || !canonical.starts_with(root) {
        return Ok(None);
    }
    Ok(Some(canonical))
}

#[cfg(all(test, not(windows)))]
mod non_windows_tests {
    use super::*;

    #[test]
    fn client_install_snapshot_is_unavailable_without_observations() {
        let snapshot = client_install_snapshot().expect("unsupported platforms return a snapshot");
        assert_eq!(snapshot, ClientInstallSnapshot::unavailable());
    }
}

#[cfg(windows)]
fn has_reparse_component(path: &std::path::Path) -> io::Result<bool> {
    use std::os::windows::fs::MetadataExt;
    use std::path::Component;

    const FILE_ATTRIBUTE_REPARSE_POINT: u32 = 0x0000_0400;
    let mut current = std::path::PathBuf::new();
    for component in path.components() {
        current.push(component.as_os_str());
        if matches!(component, Component::Prefix(_) | Component::RootDir) {
            continue;
        }
        if !matches!(component, Component::Normal(_)) {
            return Err(io::Error::new(
                io::ErrorKind::InvalidInput,
                "client installation path must be normalized",
            ));
        }
        let metadata = match std::fs::symlink_metadata(&current) {
            Ok(metadata) => metadata,
            Err(error) if error.kind() == io::ErrorKind::NotFound => return Ok(false),
            Err(error) => return Err(error),
        };
        if metadata.file_type().is_symlink()
            || metadata.file_attributes() & FILE_ATTRIBUTE_REPARSE_POINT != 0
        {
            return Ok(true);
        }
    }
    Ok(false)
}

#[cfg(windows)]
#[cfg(test)]
mod tests {
    use super::*;
    use std::{fs, io, path::PathBuf};
    use tempfile::tempdir;

    fn write_executable(path: &std::path::Path) -> io::Result<()> {
        fs::create_dir_all(path.parent().expect("fixture executable has a parent"))?;
        fs::write(path, b"synthetic executable metadata only")
    }

    fn provider<'a>(
        snapshot: &'a ClientInstallSnapshot,
        id: &ClientInstallId,
    ) -> &'a ClientInstallProvider {
        snapshot
            .clients
            .iter()
            .find(|row| &row.id == id)
            .expect("fixed provider row is present")
    }

    #[test]
    fn synthetic_windows_roots_find_only_expected_common_paths() -> io::Result<()> {
        let fixture = tempdir()?;
        let local = fixture.path().join("local");
        let program_files = fixture.path().join("program-files");
        let codex = local.join("Programs/Codex/Codex.exe");
        let claude = local.join("Claude/app-9.1.0/Claude.exe");
        let deepseek = program_files.join("DeepSeek Harness/DeepSeek Harness.exe");
        let zcode = program_files.join("ZCode/ZCode.exe");
        let zcode_nested = local.join("Programs/Z.ai/ZCode/ZCode.exe");
        write_executable(&codex)?;
        write_executable(&claude)?;
        write_executable(&deepseek)?;
        write_executable(&zcode)?;
        write_executable(&zcode_nested)?;

        let snapshot = scan_windows_client_install_snapshot(&WindowsClientInstallRoots {
            local_app_data: Some(local),
            program_files: Some(program_files),
            program_files_x86: None,
        })?;

        assert!(snapshot.available);
        assert_eq!(snapshot.clients.len(), 5);
        assert!(!provider(&snapshot, &ClientInstallId::Antigravity).installed);
        assert_eq!(
            provider(&snapshot, &ClientInstallId::Codex).executables,
            vec![codex.canonicalize()?.to_string_lossy().into_owned()]
        );
        assert_eq!(
            provider(&snapshot, &ClientInstallId::Claude).executables,
            vec![claude.canonicalize()?.to_string_lossy().into_owned()]
        );
        assert_eq!(
            provider(&snapshot, &ClientInstallId::Deepseek).executables,
            vec![deepseek.canonicalize()?.to_string_lossy().into_owned()]
        );
        assert_eq!(
            provider(&snapshot, &ClientInstallId::Zcode).executables,
            vec![
                zcode_nested.canonicalize()?.to_string_lossy().into_owned(),
                zcode.canonicalize()?.to_string_lossy().into_owned()
            ]
        );
        assert!(provider(&snapshot, &ClientInstallId::Codex).installed);
        assert!(provider(&snapshot, &ClientInstallId::Zcode).installed);
        Ok(())
    }

    #[test]
    fn wrong_names_missing_paths_and_non_local_roots_do_not_report_installs() -> io::Result<()> {
        let fixture = tempdir()?;
        let local = fixture.path().join("local");
        let wrong_codex = local.join("Programs/Codex/codex-helper.exe");
        write_executable(&wrong_codex)?;
        let snapshot = scan_windows_client_install_snapshot(&WindowsClientInstallRoots {
            local_app_data: Some(local),
            program_files: None,
            program_files_x86: None,
        })?;

        assert!(snapshot.available);
        assert!(snapshot.clients.iter().all(|row| !row.installed));
        let parent_component = fixture.path().join("local/..");
        let error = scan_windows_client_install_snapshot(&WindowsClientInstallRoots {
            local_app_data: Some(parent_component),
            program_files: None,
            program_files_x86: None,
        })
        .expect_err("non-normalized roots are rejected");
        assert_eq!(error.kind(), io::ErrorKind::InvalidInput);
        let error = scan_windows_client_install_snapshot(&WindowsClientInstallRoots {
            local_app_data: Some(PathBuf::from(r"\\server\share\Local")),
            program_files: None,
            program_files_x86: None,
        })
        .expect_err("UNC roots are not scanned");
        assert_eq!(error.kind(), io::ErrorKind::InvalidInput);
        Ok(())
    }

    #[test]
    fn registered_apps_keep_the_gui_and_the_unique_runtime_separate() -> io::Result<()> {
        let fixture = tempdir()?;
        let root = fixture.path().canonicalize()?;
        let runtime = root.join("app/resources/codex.exe");
        let names = ["ChatGPT.exe", "Codex.exe"];
        write_executable(&runtime)?;
        write_executable(&root.join("app/Codex.exe"))?;
        assert_eq!(msix::gui(&root, &names)?, None);
        write_executable(&root.join("app/resources/app.asar"))?;
        assert_eq!(
            msix::gui(&root, &names)?,
            Some(root.join("app/Codex.exe").canonicalize()?)
        );
        write_executable(&root.join("app/ChatGPT.exe"))?;
        write_executable(&root.join("app/claude.exe"))?;
        assert_eq!(
            msix::gui(&root, &names)?,
            Some(root.join("app/ChatGPT.exe").canonicalize()?)
        );
        assert_eq!(
            msix::gui(&root, &["Claude.exe"])?,
            Some(root.join("app/claude.exe").canonicalize()?)
        );
        assert_eq!(
            msix::codex_runtime(std::slice::from_ref(&root)),
            Some(runtime.canonicalize()?)
        );
        let other = root.join("other");
        write_executable(&other.join("app/resources/codex.exe"))?;
        assert_eq!(msix::codex_runtime(&[root, other]), None);
        Ok(())
    }

    #[test]
    fn packaged_hosted_images_require_the_exact_gui_and_cli_in_one_package() -> anyhow::Result<()> {
        let fixture = tempdir()?;
        let root = fixture.path().canonicalize()?;
        let gui = root.join("app/ChatGPT.exe");
        let alias = root.join("app/Codex.exe");
        let native = root.join("app/resources/codex.exe");
        let other = root.join("other/app/resources/codex.exe");
        for path in [&gui, &alias, &native, &other] {
            write_executable(path)?;
        }
        assert!(msix::codex_image_directory(&root, &gui).is_err());
        write_executable(&root.join("app/resources/app.asar"))?;
        for image in [&gui, &native] {
            assert_eq!(
                msix::codex_image_directory(&root, image)?,
                crate::inspect_local_directory(image.parent().unwrap())?
            );
        }
        assert!(msix::codex_image_directory(&root, &alias).is_err());
        assert!(msix::codex_image_directory(&root, &other).is_err());
        std::fs::remove_file(native)?;
        assert!(msix::codex_image_directory(&root, &gui).is_err());
        Ok(())
    }

    #[test]
    fn reparse_path_components_are_not_followed() -> io::Result<()> {
        use std::os::windows::fs::symlink_dir;

        let fixture = tempdir()?;
        let local = fixture.path().join("local");
        let outside = fixture.path().join("outside");
        write_executable(&outside.join("Codex/Codex.exe"))?;
        fs::create_dir_all(local.join("Programs"))?;
        symlink_dir(&outside, local.join("Programs/Codex"))?;

        let snapshot = scan_windows_client_install_snapshot(&WindowsClientInstallRoots {
            local_app_data: Some(local),
            program_files: None,
            program_files_x86: None,
        })?;
        assert!(!provider(&snapshot, &ClientInstallId::Codex).installed);
        Ok(())
    }

    #[test]
    fn duplicate_roots_and_candidates_are_deduplicated() -> io::Result<()> {
        let fixture = tempdir()?;
        let local = fixture.path().join("local");
        let codex = local.join("Programs/Codex/Codex.exe");
        write_executable(&codex)?;
        let snapshot = scan_windows_client_install_snapshot(&WindowsClientInstallRoots {
            local_app_data: Some(local.clone()),
            program_files: Some(local),
            program_files_x86: None,
        })?;
        assert_eq!(
            provider(&snapshot, &ClientInstallId::Codex)
                .executables
                .len(),
            1
        );
        Ok(())
    }

    #[test]
    fn unavailable_snapshot_has_no_client_observations() {
        assert_eq!(
            ClientInstallSnapshot::unavailable(),
            ClientInstallSnapshot {
                available: false,
                clients: Vec::new()
            }
        );
    }
}
