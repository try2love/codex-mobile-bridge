use std::path::Path;

#[derive(Clone, Copy, Debug, Eq, PartialEq, Hash)]
pub enum ProjectRootFlavor {
    Posix,
    Windows,
}

#[derive(Clone, Debug, Eq, PartialEq, Hash)]
pub struct ProjectRootKey {
    pub flavor: ProjectRootFlavor,
    pub normalized: String,
}

/// Compare the recorded and live directories of an original native session (`identity.py::same_cwd`).
pub fn same_cwd(saved: &str, runtime: &str, local_windows: bool) -> bool {
    if saved.is_empty() || runtime.is_empty() {
        return false;
    }
    if saved == runtime {
        return true;
    }
    if !local_windows {
        return false;
    }
    same_local_file(Path::new(saved), Path::new(runtime))
}

fn same_local_file(left: &Path, right: &Path) -> bool {
    let (Ok(left_canonical), Ok(right_canonical)) = (left.canonicalize(), right.canonicalize())
    else {
        return false;
    };
    #[cfg(windows)]
    {
        match (left_canonical.to_str(), right_canonical.to_str()) {
            (Some(a), Some(b)) => a.eq_ignore_ascii_case(b),
            _ => left_canonical == right_canonical,
        }
    }
    #[cfg(not(windows))]
    {
        left_canonical == right_canonical
    }
}

/// Native Windows storage uses extended paths (`\\?\`, `\\?\UNC\`); RPC strips that prefix (`organization.py::_same_cwd`).
pub fn same_rpc_cwd(left: &str, right: &str) -> bool {
    if left == right {
        return true;
    }
    if left.is_empty() || right.is_empty() {
        return false;
    }
    let looks_windows = |value: &str| {
        value.starts_with(r"\\")
            || (value.len() > 2
                && value.as_bytes()[1] == b':'
                && matches!(value.as_bytes()[2], b'/' | b'\\'))
    };
    if !looks_windows(left) && !looks_windows(right) {
        return false;
    }
    normalize_windows_rpc_path(left) == normalize_windows_rpc_path(right)
}

fn normalize_windows_rpc_path(raw: &str) -> String {
    let mut value = raw.replace('\\', "/");
    let lower_prefix = value.get(..8).map(str::to_ascii_lowercase);
    if matches!(lower_prefix.as_deref(), Some("//?/unc/" | "//./unc/")) {
        value = format!("//{}", &value[8..]);
    } else if value.starts_with("//?/") || value.starts_with("//./") {
        value = value[4..].to_owned();
    }

    let (prefix, remainder) = if let Some(rest) = value.strip_prefix("//") {
        let mut parts = rest.splitn(3, '/');
        let server = parts.next().unwrap_or_default();
        let share = parts.next().unwrap_or_default();
        let tail = parts.next().unwrap_or_default();
        (
            format!(
                "\\\\{}\\{}",
                server.to_ascii_lowercase(),
                share.to_ascii_lowercase()
            ),
            tail,
        )
    } else if value.len() >= 2 && value.as_bytes()[1] == b':' {
        let drive = (value.as_bytes()[0] as char).to_ascii_lowercase();
        let tail = value[2..].trim_start_matches('/');
        (format!("{drive}:"), tail)
    } else if value.starts_with('/') {
        ("\\".to_owned(), value.trim_start_matches('/'))
    } else {
        (String::new(), value.as_str())
    };

    let mut stack: Vec<String> = Vec::new();
    for part in remainder.split('/') {
        if part.is_empty() || part == "." {
            continue;
        }
        if part == ".." {
            stack.pop();
        } else {
            stack.push(part.to_lowercase());
        }
    }

    if prefix.ends_with(':') {
        if stack.is_empty() {
            format!("{prefix}\\")
        } else {
            format!("{prefix}\\{}", stack.join("\\"))
        }
    } else if !prefix.is_empty() {
        if stack.is_empty() {
            prefix
        } else if prefix == "\\" {
            format!("\\{}", stack.join("\\"))
        } else {
            format!("{prefix}\\{}", stack.join("\\"))
        }
    } else if stack.is_empty() {
        ".".into()
    } else {
        stack.join("\\")
    }
}

/// Compare registered project roots for display without resolving filesystem paths (`store.py::project_root_key`).
pub fn project_root_key(path: &str, platform: Option<&str>) -> Option<ProjectRootKey> {
    if path.is_empty() {
        return None;
    }
    let mut windows = path.replace('\\', "/");
    if let Some(extended) = windows.strip_prefix("//?/") {
        if extended
            .get(..4)
            .is_some_and(|prefix| prefix.eq_ignore_ascii_case("unc/"))
        {
            windows = format!("//{}", &extended[4..]);
        } else if has_drive_slash_prefix(extended) {
            windows = extended.to_owned();
        }
    }

    let drive_candidate = windows.strip_prefix('/').unwrap_or(&windows);
    if has_drive_slash_prefix(drive_candidate) {
        return Some(ProjectRootKey {
            flavor: ProjectRootFlavor::Windows,
            normalized: drive_candidate.trim_end_matches('/').to_lowercase(),
        });
    }

    let effective_platform = platform.unwrap_or(if cfg!(windows) { "win32" } else { "posix" });
    let is_win32 = matches!(effective_platform, "win32" | "windows");
    let unc =
        path.starts_with(r"\\") || path.starts_with("//?/") || (path.starts_with("//") && is_win32);
    if unc
        && !windows.starts_with("//?/")
        && !windows.starts_with("//./")
        && is_double_slash_unc(&windows)
    {
        return Some(ProjectRootKey {
            flavor: ProjectRootFlavor::Windows,
            normalized: windows.trim_end_matches('/').to_lowercase(),
        });
    }

    let trimmed = path.trim_end_matches('/');
    Some(ProjectRootKey {
        flavor: ProjectRootFlavor::Posix,
        normalized: if trimmed.is_empty() {
            "/".into()
        } else {
            trimmed.to_owned()
        },
    })
}

fn has_drive_slash_prefix(value: &str) -> bool {
    let bytes = value.as_bytes();
    bytes.len() >= 3 && bytes[0].is_ascii_alphabetic() && bytes[1] == b':' && bytes[2] == b'/'
}

fn is_double_slash_unc(value: &str) -> bool {
    let Some(rest) = value.strip_prefix("//") else {
        return false;
    };
    let mut parts = rest.split('/');
    let server = parts.next().unwrap_or_default();
    let share = parts.next().unwrap_or_default();
    !server.is_empty() && !share.is_empty()
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::fs;

    #[test]
    fn same_cwd_respects_local_windows_boundary() -> anyhow::Result<()> {
        assert!(!same_cwd("", "/work", false));
        assert!(!same_cwd("/work", "", true));
        assert!(same_cwd("/work/project", "/work/project", false));
        assert!(!same_cwd("/work/project", "/work/Project", false));

        let base = std::env::temp_dir().join(format!("cmb-identity-{}", uuid::Uuid::new_v4()));
        fs::create_dir_all(&base)?;
        let dir = base.join("Project");
        fs::create_dir_all(&dir)?;
        let exact = dir.to_string_lossy().into_owned();
        let with_dot = dir.join(".").to_string_lossy().into_owned();
        assert!(same_cwd(&exact, &with_dot, true));
        assert!(!same_cwd(&exact, &with_dot, false));
        let _ = fs::remove_dir_all(&base);
        Ok(())
    }

    #[test]
    fn windows_extended_paths_match_rpc_without_relaxing_posix_case() {
        assert!(same_rpc_cwd(r"\\?\D:\Work\Project", r"D:\Work\Project"));
        assert!(same_rpc_cwd(
            r"\\?\UNC\server\share\Project",
            r"\\server\share\Project"
        ));
        assert!(same_rpc_cwd(r"d:\WORK\Project\", r"D:/work/project"));
        assert!(!same_rpc_cwd("/work/project", "/work/Project"));
    }

    #[test]
    fn project_root_keys_preserve_windows_spellings_posix_case_and_execution_platform() {
        let expected = project_root_key("D:/Work/Project", Some("linux")).unwrap();
        for spelling in [
            r"d:\WORK\Project",
            r"\\?\D:\Work\Project",
            "/D:/Work/Project/",
        ] {
            assert_eq!(project_root_key(spelling, Some("linux")).unwrap(), expected);
        }
        assert_ne!(
            project_root_key("/mnt/d/Work/Project", Some("linux")).unwrap(),
            expected
        );
        assert_ne!(
            project_root_key(r"\\?\D:\Work\Project\child", Some("linux")).unwrap(),
            expected
        );

        assert_eq!(
            project_root_key(r"\\server\Share\Project", Some("linux")),
            project_root_key(r"\\?\UNC\SERVER\share\project", Some("linux"))
        );
        assert_ne!(
            project_root_key("//server/share/project", Some("linux")),
            project_root_key(r"\\server\share\project", Some("linux"))
        );

        for platform in ["darwin", "linux", "win32"] {
            assert_eq!(
                project_root_key("//work/Project", Some(platform)),
                project_root_key("//work/Project/", Some(platform))
            );
            let same_casefold = project_root_key("//work/Project", Some(platform))
                == project_root_key("//work/project", Some(platform));
            assert_eq!(same_casefold, platform == "win32");
        }

        let posix = project_root_key("/work/Project", Some("linux")).unwrap();
        assert_eq!(
            project_root_key("/work/Project/", Some("linux")).unwrap(),
            posix
        );
        for other in [
            "/work/project",
            r"/work\Project",
            "/work/Project/child",
            "/work/Other/../Project",
        ] {
            assert_ne!(project_root_key(other, Some("linux")).unwrap(), posix);
        }
    }
}
