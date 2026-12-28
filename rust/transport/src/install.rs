use crate::{HelperArtifact, HelperTarget, Remote};
use anyhow::{Context, Result, ensure};
use sha2::{Digest, Sha256};
use std::{
    fs::{self, OpenOptions},
    io::Read,
    path::PathBuf,
    process::Stdio,
};
use tokio::{
    io::{AsyncRead, AsyncReadExt, AsyncWriteExt},
    time::{Duration, timeout},
};

const REMOTE_INSTALL_SCRIPT: &str = r#"set -eu
version=$1
digest=$2
size=$3
platform=$(uname -s)
[ "$platform:$(uname -m)" = "$4" ] || exit 69
uid=$(id -u)
home=${HOME:?}
case "$home" in /*) ;; *) exit 70 ;; esac
home_real=$(cd "$home" 2>/dev/null && pwd -P) || exit 70
[ "$home_real" = "$home" ] || exit 70

metadata_of() {
    case "$platform" in
        Linux) stat -c "$1" -- "$3" ;;
        Darwin) stat -f "$2" "$3" ;;
        *) return 1 ;;
    esac
}

safe_directory() {
    [ -d "$1" ] && [ ! -L "$1" ] || return 1
    metadata=$(metadata_of '%u %a' '%u %Lp' "$1") || return 1
    owner=${metadata%% *}
    mode=${metadata#* }
    [ "$owner" = "$uid" ] || return 1
    mode_value=$((0$mode))
    [ $((mode_value & 18)) -eq 0 ]
}

private_directory() {
    safe_directory "$1" || return 1
    mode=$(metadata_of '%a' '%Lp' "$1") || return 1
    [ "$mode" = 700 ]
}

ensure_safe_directory() {
    if [ -L "$1" ]; then return 1; fi
    if [ ! -e "$1" ]; then mkdir -m 700 -- "$1" || return 1; fi
    safe_directory "$1"
}

directory_identity() {
    [ -d "$1" ] && [ ! -L "$1" ] || return 1
    metadata_of '%d:%i:%u:%a' '%d:%i:%u:%Lp' "$1"
}

file_identity() {
    [ -f "$1" ] && [ ! -L "$1" ] || return 1
    metadata_of '%d:%i:%u:%a:%s:%Y:%Z' '%d:%i:%u:%Lp:%z:%m:%c' "$1"
}

verified_file() {
    path=$1
    identity_before=$(file_identity "$path") || return 1
    owner=$(metadata_of '%u' '%u' "$path") || return 1
    mode=$(metadata_of '%a' '%Lp' "$path") || return 1
    actual_size=$(metadata_of '%s' '%z' "$path") || return 1
    [ "$owner" = "$uid" ] && [ "$mode" = 700 ] && [ "$actual_size" = "$size" ] || return 1
    if command -v sha256sum >/dev/null 2>&1; then
        actual_digest=$(sha256sum < "$path") || return 1
    elif command -v shasum >/dev/null 2>&1; then
        actual_digest=$(shasum -a 256 < "$path") || return 1
    else
        return 1
    fi
    actual_digest=${actual_digest%% *}
    identity_after=$(file_identity "$path") || return 1
    [ "$identity_before" = "$identity_after" ] && [ "$actual_digest" = "$digest" ]
}

safe_directory "$home" || exit 71
cache="$home/.cache"
root="$cache/codex-mobile-bridge"
ensure_safe_directory "$cache" || exit 72
ensure_safe_directory "$root" || exit 72
cache_identity=$(directory_identity "$cache") || exit 72
root_identity=$(directory_identity "$root") || exit 72
lock="$root/.install-$version-$digest.lock"
if ! mkdir -m 700 -- "$lock" 2>/dev/null; then exit 73; fi
lock_identity=
stage=
stage_identity=
empty_target_identity=
cleanup() {
    if [ -n "$stage_identity" ] && [ -d "$stage" ] && [ ! -L "$stage" ]; then
        current_stage_identity=$(directory_identity "$stage") || current_stage_identity=
        if [ "$current_stage_identity" = "$stage_identity" ] && private_directory "$stage"; then
            stage_file="$stage/bridge-remote"
            if [ -f "$stage_file" ] && [ ! -L "$stage_file" ]; then
                stage_file_owner=$(metadata_of '%u' '%u' "$stage_file") || stage_file_owner=
                stage_file_mode=$(metadata_of '%a' '%Lp' "$stage_file") || stage_file_mode=
                if [ "$stage_file_owner" = "$uid" ] && { [ "$stage_file_mode" = 600 ] || [ "$stage_file_mode" = 700 ]; }; then
                    rm -f -- "$stage_file" 2>/dev/null || :
                fi
            fi
            rmdir -- "$stage" 2>/dev/null || :
        fi
    fi
    if [ -n "$empty_target_identity" ] && [ "$(directory_identity "$target")" = "$empty_target_identity" ]; then
        rmdir "$target" 2>/dev/null || :
    fi
    if [ -n "$lock_identity" ] && [ -d "$lock" ] && [ ! -L "$lock" ]; then
        current_lock_identity=$(directory_identity "$lock") || current_lock_identity=
        if [ "$current_lock_identity" = "$lock_identity" ]; then rmdir -- "$lock" 2>/dev/null || :; fi
    fi
}
trap cleanup EXIT
trap 'exit 128' HUP INT TERM
lock_identity=$(directory_identity "$lock") || exit 73

target="$root/$version-$digest"
if [ -e "$target" ] || [ -L "$target" ]; then
    [ "$(directory_identity "$cache")" = "$cache_identity" ] || exit 74
    [ "$(directory_identity "$root")" = "$root_identity" ] || exit 74
    private_directory "$target" || exit 74
    target_identity_before=$(directory_identity "$target") || exit 74
    verified_file "$target/bridge-remote" || exit 74
    target_identity_after=$(directory_identity "$target") || exit 74
    [ "$target_identity_before" = "$target_identity_after" ] || exit 74
    printf 'REUSED\n'
    exit 0
fi

stage="$root/.stage-$version-$digest-$$"
if [ -e "$stage" ] || [ -L "$stage" ]; then exit 75; fi
mkdir -m 700 -- "$stage" || exit 75
stage_identity=$(directory_identity "$stage") || exit 75
private_directory "$stage" || exit 75
printf 'UPLOAD\n'
cat > "$stage/bridge-remote" || exit 76
chmod 700 -- "$stage/bridge-remote" || exit 76
verified_file "$stage/bridge-remote" || exit 76
stage_identity=$(directory_identity "$stage") || exit 76
stage_file_identity=$(file_identity "$stage/bridge-remote") || exit 76
[ "$(directory_identity "$cache")" = "$cache_identity" ] || exit 77
[ "$(directory_identity "$root")" = "$root_identity" ] || exit 77
if [ -e "$target" ] || [ -L "$target" ]; then exit 77; fi
if [ "$platform" = Darwin ]; then
    mkdir -m 700 "$target" || exit 77
    empty_target_identity=$(directory_identity "$target") || exit 77
    private_directory "$target" || exit 77
    ln "$stage/bridge-remote" "$target/bridge-remote" || exit 77
    [ "$stage/bridge-remote" -ef "$target/bridge-remote" ] || exit 77
    [ "$(directory_identity "$target")" = "$empty_target_identity" ] || exit 77
    empty_target_identity=
else
    mv -T -n -- "$stage" "$target" || exit 77
    if [ -e "$stage" ] || [ -L "$stage" ]; then exit 77; fi
    [ "$(directory_identity "$target")" = "$stage_identity" ] || exit 78
    [ "$(file_identity "$target/bridge-remote")" = "$stage_file_identity" ] || exit 78
fi
private_directory "$target" || exit 78
[ "$(directory_identity "$cache")" = "$cache_identity" ] && [ "$(directory_identity "$root")" = "$root_identity" ] || exit 78
verified_file "$target/bridge-remote" || exit 78
printf 'INSTALLED\n'"#;

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum HelperInstallOutcome {
    Installed,
    Reused,
}

struct LocalArtifact {
    executable: PathBuf,
    directory: PathBuf,
    version: String,
    digest: String,
    size: u64,
}

impl LocalArtifact {
    fn from_artifact(artifact: &HelperArtifact) -> Self {
        Self {
            executable: artifact.executable().to_path_buf(),
            directory: artifact.directory().to_path_buf(),
            version: artifact.version().to_owned(),
            digest: artifact.digest().to_owned(),
            size: artifact.size(),
        }
    }

    fn read_verified(&self) -> Result<Vec<u8>> {
        ensure!(
            self.size > 0 && self.size <= 256 * 1024 * 1024,
            "invalid helper size"
        );
        let directory = fs::symlink_metadata(&self.directory)?;
        ensure!(
            directory.is_dir() && !directory.file_type().is_symlink(),
            "remote helper artifact directory changed"
        );
        let canonical_directory = self.directory.canonicalize()?;
        let before = fs::symlink_metadata(&self.executable)?;
        ensure!(
            before.is_file() && !before.file_type().is_symlink() && before.len() == self.size,
            "remote helper artifact changed"
        );
        let canonical_executable = self.executable.canonicalize()?;
        ensure!(
            canonical_executable.parent() == Some(canonical_directory.as_path()),
            "remote helper artifact escaped its resource directory"
        );
        let file = OpenOptions::new()
            .read(true)
            .open(&canonical_executable)
            .context("cannot open remote helper artifact")?;
        let opened = file.metadata()?;
        ensure!(
            opened.is_file() && opened.len() == self.size && same_file_identity(&before, &opened),
            "remote helper artifact changed while opening"
        );
        let mut bytes = Vec::with_capacity(usize::try_from(self.size)?);
        file.take(self.size + 1).read_to_end(&mut bytes)?;
        ensure!(
            bytes.len() as u64 == self.size,
            "remote helper artifact size changed"
        );
        let after_handle = fs::File::open(&canonical_executable)?.metadata()?;
        let after_path = fs::symlink_metadata(&self.executable)?;
        ensure!(
            after_path.is_file()
                && !after_path.file_type().is_symlink()
                && same_file_identity(&opened, &after_handle)
                && same_file_identity(&opened, &after_path),
            "remote helper artifact changed while reading"
        );
        ensure!(
            hex::encode(Sha256::digest(&bytes)) == self.digest,
            "remote helper artifact digest mismatch"
        );
        Ok(bytes)
    }
}

pub fn safe_confirmation_text(value: &str) -> String {
    let mut safe = String::with_capacity(value.len());
    for character in value.chars() {
        if character.is_control() || is_unicode_format_character(character) {
            use std::fmt::Write;
            write!(&mut safe, "\\u{{{:04X}}}", character as u32)
                .expect("writing to a String cannot fail");
        } else {
            safe.push(character);
        }
    }
    safe
}

fn is_unicode_format_character(character: char) -> bool {
    matches!(
        character as u32,
        0x00AD
            | 0x061C
            | 0x06DD
            | 0x070F
            | 0x08E2
            | 0x180E
            | 0xFEFF
            | 0x110BD
            | 0x110CD
            | 0xE0001
            | 0x0600..=0x0605
            | 0x0890..=0x0891
            | 0x200B..=0x200F
            | 0x202A..=0x202E
            | 0x2060..=0x2064
            | 0x2066..=0x206F
            | 0xFFF9..=0xFFFB
            | 0x13430..=0x1343F
            | 0x1BCA0..=0x1BCA3
            | 0x1D173..=0x1D17A
            | 0xE0020..=0xE007F
    )
}

pub async fn install_ssh_helper(
    alias: &str,
    artifact: &HelperArtifact,
) -> Result<HelperInstallOutcome> {
    let remote = Remote::ssh(alias, artifact)?;
    let target = artifact.target();
    let artifact = LocalArtifact::from_artifact(artifact);
    let version = artifact.version.clone();
    let digest = artifact.digest.clone();
    let payload = tokio::task::spawn_blocking(move || artifact.read_verified())
        .await
        .context("remote helper artifact verification task failed")??;
    let install_command = installer_command(target, &version, &digest, payload.len() as u64);
    let mut process = remote.ssh_process(&install_command);
    let mut child = process
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .kill_on_drop(true)
        .spawn()
        .context("cannot start SSH helper installer")?;
    let mut output = child
        .stdout
        .take()
        .context("SSH helper installer stdout unavailable")?;
    let mut input = child
        .stdin
        .take()
        .context("SSH helper installer stdin unavailable")?;
    let status = timeout(Duration::from_secs(30), read_status(&mut output))
        .await
        .context("SSH helper installer preflight timed out")??;
    let outcome = match status.as_str() {
        "REUSED" => {
            drop(input);
            HelperInstallOutcome::Reused
        }
        "UPLOAD" => {
            timeout(Duration::from_secs(120), async {
                input.write_all(&payload).await?;
                input.shutdown().await
            })
            .await
            .context("SSH helper upload timed out")??;
            // The installer reads until EOF. ChildStdin::shutdown alone can
            // leave the pipe open while both sides wait for the other.
            drop(input);
            let status = timeout(Duration::from_secs(30), read_status(&mut output))
                .await
                .context("SSH helper installation verification timed out")??;
            ensure!(
                status == "INSTALLED",
                "SSH helper installation was not verified"
            );
            HelperInstallOutcome::Installed
        }
        _ => anyhow::bail!("SSH helper installer returned an invalid status"),
    };
    ensure!(
        timeout(Duration::from_secs(10), child.wait())
            .await
            .context("SSH helper installer exit timed out")??
            .success(),
        "SSH helper installer failed"
    );
    timeout(Duration::from_secs(30), remote.verify_helper())
        .await
        .context("SSH helper 部署后的验证超时")??;
    Ok(outcome)
}

async fn read_status(reader: &mut (impl AsyncRead + Unpin)) -> Result<String> {
    let mut bytes = Vec::with_capacity(16);
    loop {
        let byte = reader
            .read_u8()
            .await
            .context("SSH helper installer closed unexpectedly")?;
        if byte == b'\n' {
            return String::from_utf8(bytes).context("SSH helper installer status is not UTF-8");
        }
        ensure!(
            byte.is_ascii_uppercase(),
            "SSH helper installer status is invalid"
        );
        ensure!(bytes.len() < 16, "SSH helper installer status is too long");
        bytes.push(byte);
    }
}

fn installer_command(target: HelperTarget, version: &str, digest: &str, size: u64) -> String {
    format!(
        "exec /bin/sh -c {} bridge-helper-install {} {} {} {}",
        shell_quote(REMOTE_INSTALL_SCRIPT),
        shell_quote(version),
        shell_quote(digest),
        size,
        shell_quote(target.uname())
    )
}

fn shell_quote(value: &str) -> String {
    format!("'{}'", value.replace('\'', "'\\''"))
}

fn same_file_identity(left: &std::fs::Metadata, right: &std::fs::Metadata) -> bool {
    if left.len() != right.len() || left.modified().ok() != right.modified().ok() {
        return false;
    }
    #[cfg(unix)]
    {
        use std::os::unix::fs::MetadataExt;
        left.dev() == right.dev() && left.ino() == right.ino()
    }
    #[cfg(not(unix))]
    {
        left.created().ok() == right.created().ok()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::path::Path;

    fn artifact(root: &Path, bytes: &[u8]) -> Result<HelperArtifact> {
        let digest = hex::encode(Sha256::digest(bytes));
        fs::write(root.join("bridge-remote"), bytes)?;
        fs::write(
            root.join("bridge-remote.manifest.json"),
            serde_json::to_vec(&serde_json::json!({
                "formatVersion":1,
                "version":"0.1.0",
                "platform":"linux",
                "architecture":"x86_64",
                "executable":"bridge-remote",
                "sha256":digest,
                "size":bytes.len()
            }))?,
        )?;
        HelperArtifact::load_linux_x64(root)
    }

    #[test]
    fn installer_command_is_fixed_to_the_versioned_private_user_cache() {
        let command = installer_command(
            HelperTarget::LinuxX64,
            "0.1.0-preview.1",
            &"a".repeat(64),
            123,
        );
        assert!(command.ends_with("'Linux:x86_64'"));
        assert!(command.contains("root=\"$cache/codex-mobile-bridge\""));
        assert!(command.contains("target=\"$root/$version-$digest\""));
        assert!(command.contains("mv -T -n --"));
        assert!(command.contains("sha256sum"));
        assert!(command.contains("chmod 700"));
        assert!(!command.contains("/tmp/"));
        assert!(!command.contains("sudo"));
        assert!(!command.contains("python"));
        assert!(!command.contains("install -m"));
    }

    #[test]
    fn installer_command_keeps_strict_ssh_arguments() -> Result<()> {
        let root = tempfile::tempdir()?;
        let helper = artifact(root.path(), b"test helper")?;
        let remote = Remote::ssh("build-host", &helper)?;
        let process = remote.ssh_process(&installer_command(
            helper.target(),
            helper.version(),
            helper.digest(),
            helper.size(),
        ));
        let arguments = process
            .as_std()
            .get_args()
            .map(|argument| argument.to_string_lossy().into_owned())
            .collect::<Vec<_>>();
        for required in [
            "StrictHostKeyChecking=yes",
            "UpdateHostKeys=no",
            "ForwardAgent=no",
            "ClearAllForwardings=yes",
            "ControlMaster=no",
            "ControlPath=none",
            "PermitLocalCommand=no",
            "--",
        ] {
            assert!(arguments.iter().any(|value| value == required));
        }
        assert!(!arguments.iter().any(|value| value.contains("ProxyCommand")));
        Ok(())
    }

    #[test]
    fn accepts_only_bounded_installer_status_lines() -> Result<()> {
        let runtime = tokio::runtime::Builder::new_current_thread()
            .enable_all()
            .build()?;
        runtime.block_on(async {
            let mut input = b"UPLOAD\n".as_slice();
            assert_eq!(read_status(&mut input).await?, "UPLOAD");
            let mut invalid = b"upload\n".as_slice();
            assert!(read_status(&mut invalid).await.is_err());
            Ok::<_, anyhow::Error>(())
        })?;
        Ok(())
    }

    #[test]
    fn locally_rechecks_artifact_digest_before_any_ssh_operation() -> Result<()> {
        let root = tempfile::tempdir()?;
        let artifact = artifact(root.path(), b"synthetic Linux x86_64 helper")?;
        let local = LocalArtifact::from_artifact(&artifact);
        assert_eq!(local.read_verified()?, b"synthetic Linux x86_64 helper");

        fs::write(artifact.executable(), b"changed helper bytes")?;
        assert!(local.read_verified().is_err());
        Ok(())
    }

    #[cfg(unix)]
    #[test]
    fn locally_rejects_a_replaced_artifact_path() -> Result<()> {
        use std::os::unix::fs::symlink;

        let root = tempfile::tempdir()?;
        let artifact = artifact(root.path(), b"synthetic Linux x86_64 helper")?;
        let local = LocalArtifact::from_artifact(&artifact);
        let replacement = root.path().join("replacement");
        fs::write(&replacement, b"synthetic Linux x86_64 helper")?;
        fs::remove_file(artifact.executable())?;
        symlink(replacement, artifact.executable())?;
        assert!(local.read_verified().is_err());
        Ok(())
    }

    #[cfg(any(target_os = "linux", target_os = "macos"))]
    fn run_local_install_script(
        home: &Path,
        version: &str,
        digest: &str,
        payload: &[u8],
    ) -> Result<(std::process::ExitStatus, String)> {
        use std::io::{BufRead, BufReader, Read, Write};
        use std::process::Command;

        let mut child = Command::new("/bin/sh")
            .arg("-c")
            .arg(REMOTE_INSTALL_SCRIPT)
            .arg("bridge-helper-install")
            .arg(version)
            .arg(digest)
            .arg(payload.len().to_string())
            .arg(HelperTarget::packaged()?.uname())
            .env("HOME", home.canonicalize()?)
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::null())
            .spawn()?;
        let mut input = child.stdin.take().context("synthetic stdin unavailable")?;
        let output = child
            .stdout
            .take()
            .context("synthetic stdout unavailable")?;
        let mut output = BufReader::new(output);
        let mut first_line = String::new();
        output.read_line(&mut first_line)?;
        if first_line == "UPLOAD\n" {
            input.write_all(payload)?;
        }
        drop(input);
        let mut remaining = String::new();
        output.read_to_string(&mut remaining)?;
        let status = child.wait()?;
        Ok((status, first_line + &remaining))
    }

    #[cfg(any(target_os = "linux", target_os = "macos"))]
    #[test]
    fn mismatched_installer_target_is_rejected_before_creating_a_cache() -> Result<()> {
        let home = tempfile::tempdir()?;
        let output = std::process::Command::new("/bin/sh")
            .args([
                "-c",
                REMOTE_INSTALL_SCRIPT,
                "bridge-helper-install",
                "1.0.0",
            ])
            .arg("a".repeat(64))
            .args(["8", "Unsupported:invalid"])
            .env("HOME", home.path().canonicalize()?)
            .output()?;
        assert_eq!(output.status.code(), Some(69));
        assert!(output.stdout.is_empty());
        assert_eq!(fs::read_dir(home.path())?.count(), 0);
        Ok(())
    }

    #[cfg(any(target_os = "linux", target_os = "macos"))]
    #[test]
    fn synthetic_install_deploys_private_helper_then_reuses_exact_digest() -> Result<()> {
        use std::os::unix::fs::PermissionsExt;

        let home = tempfile::tempdir()?;
        let payload = b"synthetic Linux x86_64 helper";
        let digest = hex::encode(Sha256::digest(payload));
        let first = run_local_install_script(home.path(), "0.1.0", &digest, payload)?;
        assert!(first.0.success());
        assert_eq!(first.1, "UPLOAD\nINSTALLED\n");

        let target = home
            .path()
            .join(".cache/codex-mobile-bridge")
            .join(format!("0.1.0-{digest}"));
        let directory = fs::symlink_metadata(&target)?;
        let executable = fs::symlink_metadata(target.join("bridge-remote"))?;
        assert!(directory.is_dir() && directory.permissions().mode() & 0o777 == 0o700);
        assert!(executable.is_file() && executable.permissions().mode() & 0o777 == 0o700);
        assert_eq!(
            hex::encode(Sha256::digest(fs::read(target.join("bridge-remote"))?)),
            digest
        );

        let second = run_local_install_script(home.path(), "0.1.0", &digest, payload)?;
        assert!(second.0.success());
        assert_eq!(second.1, "REUSED\n");
        Ok(())
    }

    #[cfg(any(target_os = "linux", target_os = "macos"))]
    #[test]
    fn synthetic_install_fails_closed_on_tampering_mode_and_busy_lock() -> Result<()> {
        use std::os::unix::fs::PermissionsExt;

        let payload = b"synthetic Linux x86_64 helper";
        let digest = hex::encode(Sha256::digest(payload));

        let changed_home = tempfile::tempdir()?;
        let installed = run_local_install_script(changed_home.path(), "0.1.0", &digest, payload)?;
        assert!(installed.0.success());
        let target = changed_home
            .path()
            .join(".cache/codex-mobile-bridge")
            .join(format!("0.1.0-{digest}"));
        let executable = target.join("bridge-remote");
        fs::write(&executable, b"tampered Linux helper bytes!!")?;
        let before = fs::read(&executable)?;
        let rejected = run_local_install_script(changed_home.path(), "0.1.0", &digest, payload)?;
        assert!(!rejected.0.success());
        assert_eq!(fs::read(executable)?, before);

        let mode_home = tempfile::tempdir()?;
        let installed = run_local_install_script(mode_home.path(), "0.1.0", &digest, payload)?;
        assert!(installed.0.success());
        let target = mode_home
            .path()
            .join(".cache/codex-mobile-bridge")
            .join(format!("0.1.0-{digest}"));
        fs::set_permissions(&target, fs::Permissions::from_mode(0o755))?;
        let rejected = run_local_install_script(mode_home.path(), "0.1.0", &digest, payload)?;
        assert!(!rejected.0.success());

        let busy_home = tempfile::tempdir()?;
        let root = busy_home.path().join(".cache/codex-mobile-bridge");
        fs::create_dir_all(&root)?;
        fs::set_permissions(&root, fs::Permissions::from_mode(0o700))?;
        fs::create_dir(root.join(format!(".install-0.1.0-{digest}.lock")))?;
        let rejected = run_local_install_script(busy_home.path(), "0.1.0", &digest, payload)?;
        assert!(!rejected.0.success());
        Ok(())
    }

    #[cfg(any(target_os = "linux", target_os = "macos"))]
    #[test]
    fn synthetic_install_rejects_a_linked_target_without_touching_its_target() -> Result<()> {
        use std::os::unix::fs::symlink;

        let home = tempfile::tempdir()?;
        let outside = tempfile::tempdir()?;
        let payload = b"synthetic Linux x86_64 helper";
        let digest = hex::encode(Sha256::digest(payload));
        let root = home.path().join(".cache/codex-mobile-bridge");
        fs::create_dir_all(&root)?;
        let target = root.join(format!("0.1.0-{digest}"));
        symlink(outside.path(), &target)?;
        let rejected = run_local_install_script(home.path(), "0.1.0", &digest, payload)?;
        assert!(!rejected.0.success());
        assert_eq!(fs::read_dir(outside.path())?.count(), 0);
        assert!(fs::symlink_metadata(target)?.file_type().is_symlink());
        Ok(())
    }
}
