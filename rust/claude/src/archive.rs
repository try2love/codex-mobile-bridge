use crate::FileStamp;
use std::{collections::HashSet, fs, path::Path};
use uuid::Uuid;

#[derive(Clone, Debug)]
pub(crate) struct ArchivedFile {
    pub(crate) native_id: Uuid,
    pub(crate) stamp: FileStamp,
}

#[derive(Clone, Debug)]
pub(crate) struct ArchiveScan {
    pub(crate) files: Vec<ArchivedFile>,
    pub(crate) incomplete: Vec<Uuid>,
    pub(crate) complete: bool,
}

impl Default for ArchiveScan {
    fn default() -> Self {
        Self {
            files: Vec::new(),
            incomplete: Vec::new(),
            complete: true,
        }
    }
}

pub(crate) fn discover(profile: &Path, active: &HashSet<Uuid>) -> ArchiveScan {
    #[cfg(unix)]
    {
        unix::discover(profile, active, None, true)
    }
    #[cfg(not(unix))]
    {
        unsupported::discover(profile, active)
    }
}

#[cfg(test)]
pub(crate) fn discover_with_domain(
    profile: &Path,
    active: &HashSet<Uuid>,
    domain: Option<String>,
) -> ArchiveScan {
    #[cfg(unix)]
    {
        unix::discover(profile, active, domain, false)
    }
    #[cfg(not(unix))]
    {
        let _ = domain;
        unsupported::discover(profile, active)
    }
}

pub(crate) fn open_verified(
    profile: &Path,
    native_id: Uuid,
    expected: &FileStamp,
) -> anyhow::Result<fs::File> {
    #[cfg(unix)]
    {
        unix::open_verified(profile, native_id, expected)
    }
    #[cfg(not(unix))]
    {
        let _ = (profile, native_id, expected);
        anyhow::bail!("当前系统不支持核验 Claude 文件归档")
    }
}

#[cfg(test)]
pub(crate) fn open_verified_with_domain(
    profile: &Path,
    native_id: Uuid,
    expected: &FileStamp,
    domain: &str,
) -> anyhow::Result<fs::File> {
    #[cfg(unix)]
    {
        unix::open_verified_with_domain(profile, native_id, expected, domain)
    }
    #[cfg(not(unix))]
    {
        let _ = (profile, native_id, expected, domain);
        anyhow::bail!("当前系统不支持核验 Claude 文件归档")
    }
}

#[cfg(not(unix))]
mod unsupported {
    use super::*;

    pub(super) fn discover(profile: &Path, active: &HashSet<Uuid>) -> ArchiveScan {
        let mut result = ArchiveScan::default();
        match fs::symlink_metadata(profile) {
            Ok(metadata) if metadata.is_dir() && !metadata.file_type().is_symlink() => {}
            Ok(_) => {
                result.complete = false;
                return result;
            }
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => return result,
            Err(_) => {
                result.complete = false;
                return result;
            }
        }
        let root = profile.join("bridge-archives");
        match fs::symlink_metadata(&root) {
            Ok(metadata) if metadata.file_type().is_symlink() || !metadata.is_dir() => {
                result.complete = false;
                return result;
            }
            Ok(_) => {}
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => return result,
            Err(_) => {
                result.complete = false;
                return result;
            }
        }
        let entries = match fs::read_dir(root) {
            Ok(entries) => entries,
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => return result,
            Err(_) => {
                result.complete = false;
                return result;
            }
        };
        for entry in entries {
            let Ok(entry) = entry else {
                result.complete = false;
                continue;
            };
            let Ok(kind) = entry.file_type() else {
                result.complete = false;
                continue;
            };
            let Some(native_id) = entry
                .file_name()
                .to_str()
                .and_then(|value| Uuid::parse_str(value).ok())
            else {
                continue;
            };
            if !kind.is_symlink() && !kind.is_dir() {
                continue;
            }
            result.complete = false;
            if !active.contains(&native_id) {
                result.incomplete.push(native_id);
            }
        }
        result.incomplete.sort_unstable();
        result
    }

    #[cfg(test)]
    mod tests {
        use super::*;
        use tempfile::tempdir;

        #[test]
        fn unsupported_archive_verification_preserves_active_sessions() {
            let root = tempdir().unwrap();
            let project = root.path().join("projects/demo");
            fs::create_dir_all(&project).unwrap();
            let active_id = Uuid::new_v4();
            fs::write(
                project.join(format!("{active_id}.jsonl")),
                "{\"type\":\"user\",\"cwd\":\"C:/active\",\"message\":{\"role\":\"user\",\"content\":\"active\"}}\n",
            )
            .unwrap();
            let archive_id = Uuid::new_v4();
            fs::create_dir_all(
                root.path()
                    .join("bridge-archives")
                    .join(archive_id.to_string()),
            )
            .unwrap();

            let list = crate::ClaudeCliStore::new(root.path(), "fixture")
                .list()
                .unwrap();
            assert!(!list.complete);
            assert_eq!(list.sessions.len(), 2);
            assert!(
                list.sessions
                    .iter()
                    .any(|session| session.native_id == active_id)
            );
            let incomplete = list
                .sessions
                .iter()
                .find(|session| session.native_id == archive_id)
                .unwrap();
            assert!(incomplete.archive_incomplete);
            assert!(
                crate::ClaudeCliStore::new(root.path(), "fixture")
                    .detail(&incomplete.id, None, 10)
                    .is_err()
            );
        }
    }
}

#[cfg(unix)]
mod unix {
    use super::*;
    use anyhow::{Context, Result, bail, ensure};
    use serde::Serialize;
    use serde_json::Value;
    use std::{
        ffi::OsStr,
        io::{self, Read},
        os::unix::fs::MetadataExt,
    };

    const MAX_MANIFEST_BYTES: u64 = 64 * 1024;

    #[derive(Clone, Debug, Serialize, PartialEq)]
    #[serde(rename_all = "camelCase")]
    struct ProfileIdentity {
        config_dir: String,
        uid: u32,
        device: u64,
        inode: u64,
        domain: String,
    }

    struct OpenProfile {
        directory: fs::File,
        identity: ProfileIdentity,
    }

    pub(super) fn discover(
        profile: &Path,
        active: &HashSet<Uuid>,
        domain: Option<String>,
        use_system_domain: bool,
    ) -> ArchiveScan {
        let mut result = ArchiveScan::default();
        let mut open_profile = match open_profile(profile, None) {
            Ok(Some(profile)) => profile,
            Ok(None) => return result,
            Err(_) => {
                result.complete = false;
                return result;
            }
        };
        let root = match bridge_platform::secure_fs::open_directory_at(
            &open_profile.directory,
            OsStr::new("bridge-archives"),
        ) {
            Ok(root) => root,
            Err(error) if error.kind() == io::ErrorKind::NotFound => return result,
            Err(_) => {
                result.complete = false;
                return result;
            }
        };
        let root_metadata = match owned_directory(&root, open_profile.identity.uid) {
            Ok(metadata) if metadata.dev() == open_profile.identity.device => metadata,
            _ => {
                result.complete = false;
                return result;
            }
        };
        let names = match bridge_platform::secure_fs::directory_names(&root) {
            Ok(names) => names,
            Err(_) => {
                result.complete = false;
                return result;
            }
        };
        let native_ids = names
            .iter()
            .filter_map(|name| name.to_str().and_then(|value| Uuid::parse_str(value).ok()))
            .collect::<Vec<_>>();
        if native_ids.is_empty() {
            return result;
        }
        if native_ids
            .iter()
            .all(|native_id| active.contains(native_id))
        {
            result.complete = false;
            return result;
        }
        let domain = if use_system_domain {
            bridge_platform::local_archive_domain().ok()
        } else {
            domain
        };
        open_profile.identity.domain = domain.clone().unwrap_or_default();
        for native_id in native_ids {
            if active.contains(&native_id) {
                result.complete = false;
                continue;
            }
            if domain.is_none() {
                result.incomplete.push(native_id);
                result.complete = false;
                continue;
            }
            match inspect_bundle(&open_profile, &root, root_metadata.dev(), native_id) {
                Ok(Some((stamp, _))) => result.files.push(ArchivedFile { native_id, stamp }),
                Ok(None) => {}
                Err(_) => {
                    result.incomplete.push(native_id);
                    result.complete = false;
                }
            }
        }
        result.incomplete.sort_unstable();
        result.files.sort_by_key(|file| file.native_id);
        result
    }

    pub(super) fn open_verified(
        profile: &Path,
        native_id: Uuid,
        expected: &FileStamp,
    ) -> Result<fs::File> {
        let domain =
            bridge_platform::local_archive_domain().context("Claude 归档主机身份不可验证")?;
        open_verified_with_domain(profile, native_id, expected, &domain)
    }

    pub(super) fn open_verified_with_domain(
        profile: &Path,
        native_id: Uuid,
        expected: &FileStamp,
        domain: &str,
    ) -> Result<fs::File> {
        let profile = open_profile(profile, Some(domain))?.context("Claude 配置目录不存在")?;
        let root = bridge_platform::secure_fs::open_directory_at(
            &profile.directory,
            OsStr::new("bridge-archives"),
        )?;
        let root_metadata = owned_directory(&root, profile.identity.uid)?;
        ensure!(
            root_metadata.dev() == profile.identity.device,
            "Claude 归档必须位于原配置文件系统"
        );
        let (stamp, file) = inspect_bundle(&profile, &root, root_metadata.dev(), native_id)?
            .context("找不到 Claude Code 会话")?;
        ensure!(stamp == *expected, "Claude 归档读取期间发生变化");
        ensure!(
            crate::stamp_metadata(&file.metadata()?)? == *expected,
            "Claude 归档读取期间发生变化"
        );
        Ok(file)
    }

    fn inspect_bundle(
        profile: &OpenProfile,
        root: &fs::File,
        device: u64,
        native_id: Uuid,
    ) -> Result<Option<(FileStamp, fs::File)>> {
        let bundle = bridge_platform::secure_fs::open_directory_at(
            root,
            OsStr::new(&native_id.to_string()),
        )?;
        let bundle_metadata = owned_directory(&bundle, profile.identity.uid)?;
        ensure!(
            bundle_metadata.dev() == device,
            "Claude 归档必须位于原配置文件系统"
        );
        let manifest = bridge_platform::secure_fs::open_readonly_file_at(
            &bundle,
            OsStr::new("manifest.json"),
        )?;
        let metadata = manifest.metadata()?;
        ensure!(
            metadata.is_file()
                && metadata.uid() == profile.identity.uid
                && metadata.dev() == device
                && metadata.len() <= MAX_MANIFEST_BYTES,
            "Claude 归档记录不可验证"
        );
        let mut bytes = Vec::with_capacity(metadata.len() as usize);
        manifest
            .take(MAX_MANIFEST_BYTES + 1)
            .read_to_end(&mut bytes)?;
        ensure!(
            bytes.len() as u64 <= MAX_MANIFEST_BYTES,
            "Claude 归档记录过大"
        );
        let manifest: Value = serde_json::from_slice(&bytes).context("Claude 归档记录无效")?;
        ensure!(manifest.is_object(), "Claude 归档记录无效");
        let native = native_id.to_string();
        ensure!(
            manifest.get("schema").and_then(Value::as_u64) == Some(1)
                && manifest.get("nativeId").and_then(Value::as_str) == Some(native.as_str())
                && manifest.get("identity") == Some(&serde_json::to_value(&profile.identity)?),
            "Claude 归档身份不可验证"
        );
        let project = manifest
            .get("project")
            .and_then(Value::as_str)
            .context("Claude 归档项目身份不可验证")?;
        ensure!(
            !project.is_empty()
                && project != "."
                && project != ".."
                && !project.contains('/')
                && !project.contains('\\'),
            "Claude 归档项目身份不可验证"
        );
        let phase = manifest
            .get("phase")
            .and_then(Value::as_str)
            .context("Claude 归档事务状态不可验证")?;
        if phase == "restored" {
            return Ok(None);
        }
        ensure!(phase == "archived", "Claude 归档事务待核对");
        let projects = bridge_platform::secure_fs::open_directory_at(
            &profile.directory,
            OsStr::new("projects"),
        )?;
        owned_directory(&projects, profile.identity.uid)?;
        let project_dir =
            bridge_platform::secure_fs::open_directory_at(&projects, OsStr::new(project))?;
        let project_metadata = owned_directory(&project_dir, profile.identity.uid)?;
        ensure!(
            project_metadata.dev() == profile.identity.device,
            "Claude 会话与归档必须位于同一文件系统"
        );
        let original_name = format!("{native_id}.jsonl");
        ensure!(
            !bridge_platform::secure_fs::entry_exists_nofollow(
                &project_dir,
                OsStr::new(&original_name),
            )?,
            "Claude 归档文件冲突"
        );
        let transcript =
            bridge_platform::secure_fs::open_readonly_file_at(&bundle, OsStr::new(&original_name))?;
        let transcript_metadata = transcript.metadata()?;
        ensure!(
            transcript_metadata.is_file()
                && transcript_metadata.uid() == profile.identity.uid
                && transcript_metadata.dev() == profile.identity.device,
            "Claude 归档文件不可验证"
        );
        Ok(Some((
            crate::stamp_metadata(&transcript_metadata)?,
            transcript,
        )))
    }

    fn open_profile(profile: &Path, domain: Option<&str>) -> Result<Option<OpenProfile>> {
        match fs::symlink_metadata(profile) {
            Ok(metadata) if metadata.file_type().is_symlink() => {
                bail!("Claude 配置目录不可验证")
            }
            Ok(_) => {}
            Err(error) if error.kind() == io::ErrorKind::NotFound => return Ok(None),
            Err(error) => return Err(error.into()),
        }
        let canonical_path = fs::canonicalize(profile)?;
        ensure!(canonical_path.is_absolute(), "Claude 配置目录不可验证");
        let directory =
            bridge_platform::secure_fs::open_absolute_directory_nofollow(&canonical_path)?;
        let metadata = owned_directory(&directory, bridge_platform::secure_fs::effective_uid())?;
        let config_dir = canonical_path
            .to_str()
            .context("Claude 配置路径不可验证")?
            .to_owned();
        Ok(Some(OpenProfile {
            directory,
            identity: ProfileIdentity {
                config_dir,
                uid: metadata.uid(),
                device: metadata.dev(),
                inode: metadata.ino(),
                domain: domain.unwrap_or_default().to_owned(),
            },
        }))
    }

    fn owned_directory(file: &fs::File, uid: u32) -> Result<fs::Metadata> {
        let metadata = file.metadata()?;
        ensure!(
            metadata.is_dir() && metadata.uid() == uid,
            "Claude 归档目录归属不可验证"
        );
        Ok(metadata)
    }

    #[cfg(test)]
    pub(super) fn test_identity(profile: &Path, domain: &str) -> Result<Value> {
        let profile = open_profile(profile, Some(domain))?.context("profile missing")?;
        Ok(serde_json::to_value(profile.identity)?)
    }

    #[cfg(test)]
    pub(super) fn write_test_manifest(
        profile: &Path,
        native_id: Uuid,
        project: &str,
        domain: &str,
        phase: &str,
    ) -> Result<()> {
        let identity = test_identity(profile, domain)?;
        let bundle = profile.join("bridge-archives").join(native_id.to_string());
        fs::create_dir_all(&bundle)?;
        fs::write(
            bundle.join("manifest.json"),
            serde_json::to_vec(&serde_json::json!({
                "schema": 1,
                "nativeId": native_id.to_string(),
                "project": project,
                "identity": identity,
                "phase": phase,
            }))?,
        )?;
        Ok(())
    }

    #[cfg(test)]
    mod tests {
        use super::*;
        use tempfile::{TempDir, tempdir};

        const DOMAIN: &str = "linux:0123456789abcdef0123456789abcdef";

        fn fixture() -> (TempDir, Uuid) {
            let root = tempdir().unwrap();
            let native_id = Uuid::new_v4();
            fs::create_dir_all(root.path().join("projects/demo")).unwrap();
            let bundle = root
                .path()
                .join("bridge-archives")
                .join(native_id.to_string());
            fs::create_dir_all(&bundle).unwrap();
            write_test_manifest(root.path(), native_id, "demo", DOMAIN, "archived").unwrap();
            fs::write(
                bundle.join(format!("{native_id}.jsonl")),
                concat!(
                    "{\"type\":\"user\",\"cwd\":\"/fixture/project\",\"message\":{\"role\":\"user\",\"content\":\"question\"}}\n",
                    "{\"type\":\"assistant\",\"cwd\":\"/fixture/project\",\"message\":{\"role\":\"assistant\",\"model\":\"claude-test\",\"content\":\"answer\"}}\n"
                ),
            )
            .unwrap();
            (root, native_id)
        }

        fn store(root: &TempDir) -> crate::ClaudeCliStore {
            crate::ClaudeCliStore::new(root.path(), "fixture").with_archive_domain(DOMAIN)
        }

        #[test]
        fn archived_history_uses_the_existing_detail_and_pagination_path() {
            let (root, native_id) = fixture();
            let store = store(&root);
            let list = store.list().unwrap();
            assert!(list.complete);
            assert_eq!(list.sessions.len(), 1);
            let session = &list.sessions[0];
            assert_eq!(session.native_id, native_id);
            assert!(session.archived);
            assert!(!session.archive_incomplete);
            assert_eq!(session.cwd, "/fixture/project");
            assert!(!session.capabilities.send);
            let first = store.detail(&session.id, None, 1).unwrap();
            assert_eq!(first.messages[0].text, "answer");
            assert!(first.history.has_more);
            let older = store
                .detail(&session.id, first.history.before.as_deref(), 1)
                .unwrap();
            assert_eq!(older.messages[0].text, "question");
        }

        #[test]
        fn malformed_archive_is_incomplete_and_does_not_hide_valid_history() {
            let (root, valid_id) = fixture();
            let invalid_id = Uuid::new_v4();
            let invalid_bundle = root
                .path()
                .join("bridge-archives")
                .join(invalid_id.to_string());
            fs::create_dir_all(&invalid_bundle).unwrap();
            fs::write(invalid_bundle.join("manifest.json"), b"not-json").unwrap();

            let store = store(&root);
            let list = store.list().unwrap();
            assert!(!list.complete);
            assert_eq!(list.sessions.len(), 2);
            let valid = list
                .sessions
                .iter()
                .find(|session| session.native_id == valid_id)
                .unwrap();
            assert!(valid.archived);
            let incomplete = list
                .sessions
                .iter()
                .find(|session| session.native_id == invalid_id)
                .unwrap();
            assert!(incomplete.archive_incomplete);
            assert!(incomplete.cwd.is_empty());
            assert!(!incomplete.capabilities.send);
            assert!(store.detail(&incomplete.id, None, 10).is_err());
        }

        #[test]
        fn oversized_manifest_becomes_an_incomplete_placeholder() {
            let (root, native_id) = fixture();
            let manifest = root
                .path()
                .join("bridge-archives")
                .join(native_id.to_string())
                .join("manifest.json");
            fs::write(&manifest, vec![b' '; MAX_MANIFEST_BYTES as usize + 1]).unwrap();

            let list = store(&root).list().unwrap();
            assert!(!list.complete);
            assert_eq!(list.sessions.len(), 1);
            assert!(list.sessions[0].archive_incomplete);
            assert!(store(&root).detail(&list.sessions[0].id, None, 10).is_err());
        }

        #[test]
        fn active_session_wins_native_id_conflict_and_list_is_incomplete() {
            let (root, native_id) = fixture();
            fs::write(
                root.path()
                    .join("projects/demo")
                    .join(format!("{native_id}.jsonl")),
                "{\"type\":\"user\",\"cwd\":\"/active\",\"message\":{\"role\":\"user\",\"content\":\"active\"}}\n",
            )
            .unwrap();
            let list = store(&root).list().unwrap();
            assert!(!list.complete);
            assert_eq!(list.sessions.len(), 1);
            assert!(!list.sessions[0].archived);
            assert!(!list.sessions[0].archive_incomplete);
            assert_eq!(list.sessions[0].cwd, "/active");
        }

        #[test]
        fn restored_archives_are_skipped_and_interrupted_archives_are_incomplete() {
            let root = tempdir().unwrap();
            fs::create_dir_all(root.path().join("projects/demo")).unwrap();
            let restored = Uuid::new_v4();
            let interrupted = Uuid::new_v4();
            for (native_id, phase) in [(restored, "restored"), (interrupted, "preparing")] {
                let bundle = root
                    .path()
                    .join("bridge-archives")
                    .join(native_id.to_string());
                fs::create_dir_all(&bundle).unwrap();
                write_test_manifest(root.path(), native_id, "demo", DOMAIN, phase).unwrap();
                fs::write(bundle.join(format!("{native_id}.jsonl")), b"unused\n").unwrap();
            }
            let list = crate::ClaudeCliStore::new(root.path(), "fixture")
                .with_archive_domain(DOMAIN)
                .list()
                .unwrap();
            assert!(!list.complete);
            assert_eq!(list.sessions.len(), 1);
            assert_eq!(list.sessions[0].native_id, interrupted);
            assert!(list.sessions[0].archive_incomplete);
        }

        #[test]
        fn archive_identity_mismatch_and_symlinked_transcript_fail_closed() {
            let (root, native_id) = fixture();
            let manifest_path = root
                .path()
                .join("bridge-archives")
                .join(native_id.to_string())
                .join("manifest.json");
            let mut manifest: Value =
                serde_json::from_slice(&fs::read(&manifest_path).unwrap()).unwrap();
            manifest["identity"]["domain"] =
                Value::String("linux:ffffffffffffffffffffffffffffffff".into());
            fs::write(&manifest_path, serde_json::to_vec(&manifest).unwrap()).unwrap();
            let list = store(&root).list().unwrap();
            assert!(!list.complete);
            assert_eq!(list.sessions.len(), 1);
            assert!(list.sessions[0].archive_incomplete);

            let (root, native_id) = fixture();
            let bundle = root
                .path()
                .join("bridge-archives")
                .join(native_id.to_string());
            fs::remove_file(bundle.join(format!("{native_id}.jsonl"))).unwrap();
            let external = root.path().join("outside.jsonl");
            fs::write(&external, b"private\n").unwrap();
            std::os::unix::fs::symlink(external, bundle.join(format!("{native_id}.jsonl")))
                .unwrap();
            let list = store(&root).list().unwrap();
            assert!(!list.complete);
            assert_eq!(list.sessions.len(), 1);
            assert!(list.sessions[0].archive_incomplete);
        }

        #[test]
        fn copied_archive_is_bound_to_the_original_profile_identity() {
            let (original, native_id) = fixture();
            let copied = tempdir().unwrap();
            fs::create_dir_all(copied.path().join("projects/demo")).unwrap();
            let source = original
                .path()
                .join("bridge-archives")
                .join(native_id.to_string());
            let destination = copied
                .path()
                .join("bridge-archives")
                .join(native_id.to_string());
            fs::create_dir_all(&destination).unwrap();
            fs::copy(
                source.join("manifest.json"),
                destination.join("manifest.json"),
            )
            .unwrap();
            fs::copy(
                source.join(format!("{native_id}.jsonl")),
                destination.join(format!("{native_id}.jsonl")),
            )
            .unwrap();

            let list = store(&copied).list().unwrap();
            assert!(!list.complete);
            assert_eq!(list.sessions.len(), 1);
            assert!(list.sessions[0].archive_incomplete);
        }

        #[test]
        fn unsupported_host_domain_keeps_only_incomplete_native_ids() {
            let (root, native_id) = fixture();
            let scan = discover(root.path(), &HashSet::new(), None, false);
            assert!(!scan.complete);
            assert!(scan.files.is_empty());
            assert_eq!(scan.incomplete, vec![native_id]);
        }
    }
}
