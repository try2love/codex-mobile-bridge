use crate::{HelperArtifact, HelperTarget, Query, Response, artifact::valid_version, exchange};
use anyhow::{Context, Result, bail, ensure};
use async_trait::async_trait;
use bridge_app::{
    DiscoveryDiagnosticsReader, Library, ModelCatalogReader, RemoteWriter, SessionObserver,
};
use bridge_domain::{
    Delivery, DiscoveryDiagnostics, DiscoveryOrigin, DiscoveryPhase, DiscoveryReadState,
    DiscoveryReason, DiscoveryStatus, History, HistoryDetail, HistoryPage, ModelCatalog, Page,
    Search, SessionObservation,
};
use std::{
    path::{Path, PathBuf},
    process::Stdio,
};
use tokio::process::Command;
use uuid::Uuid;
#[cfg(all(test, windows))]
#[path = "ssh_tests/windows_ssh.rs"]
mod windows_ssh;

enum Target {
    Ssh {
        alias: String,
    },
    #[cfg_attr(not(windows), allow(dead_code))]
    Wsl {
        distribution: String,
        user: String,
        codex_home: String,
        helper: PathBuf,
    },
}

pub struct Remote {
    target: Target,
    helper_target: HelperTarget,
    version: String,
    digest: String,
    #[cfg(all(test, windows))]
    ssh_test: Option<(PathBuf, PathBuf)>,
}

impl Remote {
    pub fn ssh(alias: &str, artifact: &HelperArtifact) -> Result<Self> {
        Self::ssh_target(
            alias,
            artifact.target(),
            artifact.version(),
            artifact.digest(),
        )
    }

    fn ssh_target(
        alias: &str,
        helper_target: HelperTarget,
        version: &str,
        digest: &str,
    ) -> Result<Self> {
        ensure!(
            !alias.is_empty()
                && !alias.starts_with('-')
                && alias.len() <= 255
                && !alias.chars().any(char::is_whitespace)
                && !alias.chars().any(char::is_control),
            "invalid SSH alias"
        );
        ensure!(valid_version(version), "invalid helper version");
        ensure!(
            digest.len() == 64 && digest.bytes().all(|byte| byte.is_ascii_hexdigit()),
            "invalid helper digest"
        );
        Ok(Self {
            target: Target::Ssh {
                alias: alias.into(),
            },
            helper_target,
            version: version.into(),
            digest: digest.to_ascii_lowercase(),
            #[cfg(all(test, windows))]
            ssh_test: None,
        })
    }

    pub fn wsl(
        distribution: &str,
        user: &str,
        codex_home: &str,
        helper: impl AsRef<Path>,
        version: &str,
        digest: &str,
    ) -> Result<Self> {
        validate_wsl_value(distribution, "distribution")?;
        validate_wsl_value(user, "user")?;
        ensure!(
            codex_home.starts_with('/')
                && !codex_home.starts_with("//")
                && !codex_home.contains('\\')
                && !codex_home.chars().any(char::is_control),
            "invalid WSL Codex home"
        );
        ensure!(valid_version(version), "invalid helper version");
        ensure!(
            digest.len() == 64 && digest.bytes().all(|byte| byte.is_ascii_hexdigit()),
            "invalid helper digest"
        );
        let helper = helper.as_ref();
        ensure!(
            helper.is_absolute() && helper.is_file(),
            "invalid WSL helper path"
        );
        Ok(Self {
            target: Target::Wsl {
                distribution: distribution.into(),
                user: user.into(),
                codex_home: codex_home.into(),
                helper: helper.to_path_buf(),
            },
            helper_target: HelperTarget::LinuxX64,
            version: version.into(),
            digest: digest.to_ascii_lowercase(),
            #[cfg(all(test, windows))]
            ssh_test: None,
        })
    }

    pub(crate) fn ssh_process(&self, command: &str) -> Command {
        let mut process = Command::new("ssh");
        #[cfg(all(test, windows))]
        if let Some((executable, config)) = &self.ssh_test {
            process = Command::new(executable);
            process.arg("-F").arg(config);
        }
        #[cfg(windows)]
        process.creation_flags(0x08000000);
        process.args([
            "-T",
            "-o",
            "BatchMode=yes",
            "-o",
            "StrictHostKeyChecking=yes",
            "-o",
            "UpdateHostKeys=no",
            "-o",
            "ForwardAgent=no",
            "-o",
            "ClearAllForwardings=yes",
            "-o",
            "ControlMaster=no",
            "-o",
            "ControlPath=none",
            "-o",
            "PermitLocalCommand=no",
            "-o",
            "ConnectTimeout=8",
            "--",
            match &self.target {
                Target::Ssh { alias } => alias,
                Target::Wsl { .. } => unreachable!("WSL target cannot use SSH"),
            },
            command,
        ]);
        process
    }

    fn helper_command(&self) -> String {
        format!(
            r#"test "$(uname -s):$(uname -m)" = "{}" || exit 1; cache="$HOME/.cache/codex-mobile-bridge/{}-{}"; file="$cache/bridge-remote"; test -d "$cache" && test ! -L "$cache" && test -f "$file" && test ! -L "$file" || exit 1; if command -v sha256sum >/dev/null; then sum=$(sha256sum < "$file"); else sum=$(shasum -a 256 < "$file"); fi; test "${{sum%% *}}" = "{}" && BRIDGE_HELPER_CACHE="$cache" exec "$file""#,
            self.helper_target.uname(),
            self.version,
            self.digest,
            self.digest
        )
    }

    #[cfg(windows)]
    fn wsl_process(&self) -> Result<Command> {
        let Target::Wsl {
            distribution,
            user,
            codex_home,
            helper,
        } = &self.target
        else {
            bail!("not a WSL target")
        };
        let helper = windows_path_to_wsl(helper)?;
        let cache = format!("{}-{}", self.version, self.digest);
        let script = r#"set -eu
test -f "$2" && test ! -L "$2" && test -x "$2" || exit 1
exec 3< "$2"
sum=$(/usr/bin/sha256sum < /proc/self/fd/3)
test "${sum%% *}" = "$3" || exit 1
if [ "$#" -eq 5 ]; then
  exec /proc/self/fd/3 --wsl-profile "$5" "$1"
fi
if [ "$#" -eq 6 ] && { [ "$6" = --claude-history ] || [ "$6" = --claude-control ]; }; then
  exec /proc/self/fd/3 "$6" "$5" "$1"
fi
test "$#" -eq 4 || exit 1
export CODEX_HOME="$1"
export BRIDGE_HELPER_CACHE="$HOME/.cache/codex-mobile-bridge/$4"
exec /proc/self/fd/3"#;
        let mut process = Command::new("wsl.exe");
        process
            .creation_flags(0x08000000)
            .args([
                "--distribution",
                distribution,
                "--user",
                user,
                "--exec",
                "/bin/sh",
                "-c",
                script,
                "bridge-wsl-helper",
                codex_home,
                &helper,
                &self.digest,
                &cache,
            ])
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::null())
            .kill_on_drop(true);
        Ok(process)
    }

    #[cfg(windows)]
    pub async fn wsl_profile(
        &self,
        provider: bridge_domain::WslProvider,
        operation: crate::WslProfileOperation,
    ) -> Result<crate::WslProfileProof> {
        let Target::Wsl {
            user, codex_home, ..
        } = &self.target
        else {
            bail!("profile checks require WSL");
        };
        let mut command = self.wsl_process()?;
        command.arg(user);
        let accounts = !matches!(operation, crate::WslProfileOperation::Register);
        let reply = self
            .exchange_with_helper(
                &mut command,
                Query::WslProfile {
                    provider,
                    operation,
                },
            )
            .await?;
        let Response::WslProfile(proof) = reply else {
            bail!("WSL profile unavailable");
        };
        ensure!(
            proof.user == *user
                && proof.provider == provider
                && proof.accounts.is_some() == accounts
                && (!accounts || proof.directory == *codex_home),
            "WSL profile mismatch"
        );
        Ok(proof)
    }

    pub async fn terminal_channel(&self, thread: Uuid) -> Result<crate::TerminalChannel> {
        ensure!(
            !thread.is_nil() && self.helper_target.platform() == "linux",
            "unsupported terminal target"
        );
        ensure!(
            matches!(&self.target, Target::Ssh { .. }),
            "terminal requires a registered SSH target"
        );
        let mut child = self
            .ssh_process(&format!("{} --terminal", self.helper_command()))
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::null())
            .kill_on_drop(true)
            .spawn()?;
        let hello = exchange(
            child.stdout.as_mut().context("no helper stdout")?,
            child.stdin.as_mut().context("no helper stdin")?,
            Query::Hello,
        )
        .await?;
        self.validate_hello(&hello)?;
        Ok(crate::TerminalChannel::new(child, thread))
    }

    pub async fn claude_channel(&self, target: String, id: String) -> Result<crate::ClaudeChannel> {
        crate::claude::claude_session_id(&target, &id)?;
        ensure!(
            self.helper_target.platform() == "linux",
            "unsupported Claude target"
        );
        let mut process = match &self.target {
            Target::Ssh { .. } => {
                self.ssh_process(&format!("{} --claude-control", self.helper_command()))
            }
            #[cfg(windows)]
            Target::Wsl { user, .. } => {
                let mut process = self.wsl_process()?;
                process.args([user.as_str(), "--claude-control"]);
                process
            }
            #[cfg(not(windows))]
            Target::Wsl { .. } => bail!("WSL targets are only available on Windows"),
        };
        let mut child = process
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::null())
            .kill_on_drop(true)
            .spawn()?;
        let hello = exchange(
            child.stdout.as_mut().context("no helper stdout")?,
            child.stdin.as_mut().context("no helper stdin")?,
            Query::Hello,
        )
        .await?;
        self.validate_hello(&hello)?;
        Ok(crate::ClaudeChannel::new(child, target, id))
    }

    pub(crate) async fn call(&self, query: Query) -> Result<Response> {
        #[cfg(not(windows))]
        if matches!(&self.target, Target::Wsl { .. }) {
            bail!("WSL targets are only available on Windows");
        }
        let claude = matches!(&query, Query::ClaudeRead { .. });
        if claude {
            ensure!(
                self.helper_target.platform() == "linux",
                "unsupported Claude history target"
            );
        }
        let mut process = match &self.target {
            Target::Ssh { .. } if claude => {
                self.ssh_process(&format!("{} --claude-history", self.helper_command()))
            }
            Target::Ssh { .. } => self.ssh_process(&self.helper_command()),
            #[cfg(windows)]
            Target::Wsl { user, .. } if claude => {
                let mut command = self.wsl_process()?;
                command.args([user.as_str(), "--claude-history"]);
                command
            }
            #[cfg(windows)]
            Target::Wsl { .. } => self.wsl_process()?,
            #[cfg(not(windows))]
            Target::Wsl { .. } => bail!("WSL targets are only available on Windows"),
        };
        self.exchange_with_helper(&mut process, query).await
    }

    async fn exchange_with_helper(&self, process: &mut Command, query: Query) -> Result<Response> {
        let mut child = process
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::null())
            .kill_on_drop(true)
            .spawn()?;
        let mut input = child.stdout.take().context("no helper stdout")?;
        let mut output = child.stdin.take().context("no helper stdin")?;
        let hello = exchange(&mut input, &mut output, Query::Hello).await?;
        self.validate_hello(&hello)?;
        let response = if matches!(query, Query::Hello) {
            hello
        } else {
            exchange(&mut input, &mut output, query).await?
        };
        drop(output);
        ensure!(
            tokio::time::timeout(std::time::Duration::from_secs(3), child.wait())
                .await??
                .success(),
            "remote helper failed"
        );
        Ok(response)
    }

    fn validate_hello(&self, response: &Response) -> Result<()> {
        match response {
            Response::Hello { os, arch, version }
                if os == self.helper_target.platform()
                    && arch == self.helper_target.architecture()
                    && version == &self.version =>
            {
                Ok(())
            }
            _ => bail!("remote helper target or version mismatch"),
        }
    }

    pub async fn verify_helper(&self) -> Result<()> {
        self.call(Query::Hello).await?;
        Ok(())
    }
}

fn validate_wsl_value(value: &str, name: &str) -> Result<()> {
    ensure!(
        !value.is_empty()
            && value.trim() == value
            && !value.starts_with('-')
            && value.len() <= 256
            && !value.chars().any(char::is_control),
        "invalid WSL {name}"
    );
    Ok(())
}

#[cfg(windows)]
fn windows_path_to_wsl(path: &Path) -> Result<String> {
    use std::path::{Component, Prefix};

    let mut components = path.components();
    let Some(Component::Prefix(prefix)) = components.next() else {
        bail!("WSL helper must be on a local Windows drive");
    };
    let (Prefix::Disk(drive) | Prefix::VerbatimDisk(drive)) = prefix.kind() else {
        bail!("WSL helper UNC and device paths are unsupported");
    };
    ensure!(
        drive.is_ascii_alphabetic() && components.next() == Some(Component::RootDir),
        "invalid WSL helper drive"
    );
    ensure!(
        components.clone().next().is_some(),
        "missing WSL helper name"
    );
    let mut mounted = format!("/mnt/{}", char::from(drive.to_ascii_lowercase()));
    for component in components {
        let Component::Normal(name) = component else {
            bail!("invalid WSL helper path");
        };
        let name = name.to_str().context("WSL helper path is not Unicode")?;
        ensure!(
            !name.contains([':', '/', '\\']) && !name.chars().any(char::is_control),
            "invalid WSL helper path component"
        );
        mounted.push('/');
        mounted.push_str(name);
    }
    Ok(mounted)
}

#[async_trait]
impl Library for Remote {
    async fn subagents(
        &self,
        thread: Uuid,
        agent: Option<Uuid>,
    ) -> Result<bridge_domain::subagents::Subagents> {
        match self.call(Query::Subagents { thread, agent }).await? {
            Response::Subagents(view) if view.matches(thread, agent) => Ok(view),
            _ => bail!("remote subagents unavailable"),
        }
    }

    async fn list(&self, search: Search) -> Result<Page> {
        match self.call(Query::List(search)).await? {
            Response::List(page) => Ok(page),
            _ => bail!("remote list unavailable"),
        }
    }

    async fn history(&self, thread: Uuid, limit: u16) -> Result<History> {
        match self.call(Query::History { thread, limit }).await? {
            Response::History(history) if history.session.id == thread => Ok(history),
            _ => bail!("remote history unavailable"),
        }
    }

    async fn history_page(
        &self,
        thread: Uuid,
        before: Option<String>,
        limit: u16,
    ) -> Result<HistoryPage> {
        match self
            .call(Query::HistoryPage {
                thread,
                before,
                limit,
            })
            .await?
        {
            Response::HistoryPage(page) if page.session.id == thread => Ok(page),
            _ => bail!("remote history pagination unavailable"),
        }
    }

    async fn history_detail(
        &self,
        thread: Uuid,
        key: String,
        version: String,
        offset: usize,
    ) -> Result<HistoryDetail> {
        match self
            .call(Query::HistoryDetail {
                thread,
                key,
                version,
                offset,
            })
            .await?
        {
            Response::HistoryDetail(detail) => Ok(detail),
            _ => bail!("remote history details unavailable"),
        }
    }

    async fn history_file_patch(
        &self,
        thread: Uuid,
        request: bridge_domain::HistoryFileRequest,
    ) -> Result<bridge_domain::HistoryFilePatch> {
        ensure!(
            !thread.is_nil() && request.validate(),
            "invalid history file request"
        );
        let selection = request.selection;
        let offset = request.offset;
        match self
            .call(Query::HistoryFilePatch { thread, request })
            .await?
        {
            Response::HistoryFilePatch(patch)
                if patch.selection == selection
                    && patch.offset == offset
                    && patch.path.chars().count() <= 4096
                    && patch.text.chars().count() <= bridge_domain::HistoryFileRequest::CHARS
                    && patch.next.is_none_or(|next| {
                        next > offset && next == offset + patch.text.chars().count()
                    })
                    && (patch.available
                        || patch.text.is_empty()
                            && patch.next.is_none()
                            && !patch.complete_file) =>
            {
                Ok(patch)
            }
            _ => bail!("remote history file patches unavailable"),
        }
    }
}

#[async_trait]
impl ModelCatalogReader for Remote {
    async fn models(&self, thread: Uuid) -> Result<ModelCatalog> {
        match self.call(Query::ModelCatalog { thread }).await? {
            Response::ModelCatalog(catalog) if catalog.kind == "models" => Ok(catalog),
            _ => bail!("remote model catalog unavailable"),
        }
    }
}

#[async_trait]
impl SessionObserver for Remote {
    async fn observe(&self, thread: Uuid) -> Result<SessionObservation> {
        match self.call(Query::Observe { thread }).await? {
            Response::Observe(observation) => validate_observation(thread, observation),
            _ => bail!("remote observation unavailable"),
        }
    }

    async fn active_turn_id(&self, thread: Uuid) -> Result<Option<String>> {
        ensure!(!thread.is_nil(), "remote thread ID cannot be nil");
        match self.call(Query::ActiveTurn { thread }).await? {
            Response::ActiveTurn {
                thread: observed_thread,
                turn,
            } => {
                ensure!(
                    observed_thread == thread,
                    "remote active turn returned a different thread"
                );
                ensure!(
                    turn.as_deref().is_none_or(valid_turn_id),
                    "remote active turn ID is invalid"
                );
                Ok(turn)
            }
            _ => bail!("remote active turn unavailable"),
        }
    }
}

#[async_trait]
impl DiscoveryDiagnosticsReader for Remote {
    async fn discovery_diagnostics(&self, thread: Option<Uuid>) -> Result<DiscoveryDiagnostics> {
        match self.call(Query::DiscoveryDiagnostics { thread }).await? {
            Response::DiscoveryDiagnostics(diagnostics) => {
                validate_discovery_diagnostics(diagnostics)
            }
            _ => bail!("remote diagnostics unavailable"),
        }
    }
}

#[async_trait]
impl RemoteWriter for Remote {
    async fn stop(&self, thread: Uuid, turn: String, request: Uuid) -> Result<Delivery> {
        match self
            .call(Query::Stop {
                thread,
                turn,
                request,
            })
            .await?
        {
            Response::Delivery(delivery) => Ok(delivery),
            _ => bail!("remote stop unavailable"),
        }
    }

    async fn send_text(&self, thread: Uuid, request: Uuid, text: String) -> Result<Delivery> {
        ensure!(
            !thread.is_nil() && !request.is_nil(),
            "remote send identity is invalid"
        );
        ensure!(
            !text.trim().is_empty()
                && text.len() <= 30 * 1024
                && !text.chars().any(|character| {
                    character.is_control() && !matches!(character, '\n' | '\t')
                }),
            "remote message is invalid"
        );
        match self
            .call(Query::Send {
                thread,
                request,
                text,
            })
            .await?
        {
            Response::Delivery(delivery) => Ok(delivery),
            _ => bail!("remote send unavailable"),
        }
    }
}

fn validate_discovery_diagnostics(
    diagnostics: DiscoveryDiagnostics,
) -> Result<DiscoveryDiagnostics> {
    if diagnostics.status == DiscoveryStatus::Unavailable {
        ensure!(
            diagnostics.phase == DiscoveryPhase::Store
                && diagnostics.reason == Some(DiscoveryReason::StoreReadFailed)
                && diagnostics.home_source.is_none()
                && diagnostics.counts.is_none()
                && diagnostics.schema.is_none()
                && diagnostics.target.is_none(),
            "invalid remote unavailable diagnostics"
        );
        return Ok(diagnostics);
    }

    ensure!(
        diagnostics.phase == DiscoveryPhase::Discovery
            && diagnostics.reason.is_none()
            && diagnostics.home_source.is_some(),
        "invalid remote diagnostics status"
    );
    let counts = diagnostics
        .counts
        .as_ref()
        .context("remote diagnostics counts are missing")?;
    ensure!(
        diagnostics.schema.is_some(),
        "remote diagnostics schema is missing"
    );
    let visible_sources = counts
        .desktop
        .checked_add(counts.cli)
        .and_then(|count| count.checked_add(counts.ide))
        .context("remote diagnostics counts overflow")?;
    let total_sources = visible_sources
        .checked_add(counts.other)
        .and_then(|count| count.checked_add(counts.subagent))
        .context("remote diagnostics counts overflow")?;
    ensure!(
        counts.visible <= visible_sources && counts.archived <= total_sources,
        "inconsistent remote diagnostics counts"
    );

    if let Some(target) = &diagnostics.target {
        ensure!(
            target.found == target.origin.is_some() && target.found == target.archived.is_some(),
            "inconsistent remote diagnostics target"
        );
        if !target.found {
            ensure!(
                target.reason == DiscoveryReason::Missing
                    && target.read == DiscoveryReadState::Unavailable,
                "invalid missing remote diagnostics target"
            );
        } else {
            match target.origin.context("remote target origin is missing")? {
                DiscoveryOrigin::Subagent => ensure!(
                    target.reason == DiscoveryReason::Subagent
                        && target.read == DiscoveryReadState::Unavailable,
                    "invalid subagent diagnostics target"
                ),
                DiscoveryOrigin::Other => ensure!(
                    target.reason == DiscoveryReason::UnsupportedOrigin
                        && target.read == DiscoveryReadState::Unavailable,
                    "invalid unsupported diagnostics target"
                ),
                DiscoveryOrigin::Desktop | DiscoveryOrigin::Cli | DiscoveryOrigin::Ide => {
                    match target.reason {
                        DiscoveryReason::Readable => ensure!(
                            target.read == DiscoveryReadState::Ready,
                            "readable remote diagnostics target is not ready"
                        ),
                        DiscoveryReason::RolloutMissing
                        | DiscoveryReason::RolloutOutsideHome
                        | DiscoveryReason::RolloutUnreadable => ensure!(
                            target.read == DiscoveryReadState::Unavailable,
                            "unreadable remote diagnostics target is marked ready"
                        ),
                        _ => bail!("invalid remote diagnostics target reason"),
                    }
                }
            }
        }
    }

    Ok(diagnostics)
}

fn validate_observation(
    thread: Uuid,
    observation: SessionObservation,
) -> Result<SessionObservation> {
    if !observation.loaded {
        ensure!(
            matches!(
                observation.reason.as_deref(),
                Some("notLoaded" | "runtimeNotRunning")
            ) && observation.thread_id.is_none()
                && observation.source.is_none()
                && observation.provider.is_none()
                && observation.cwd.is_none()
                && observation.proxy_generation.is_none()
                && observation.owner_verified.is_none()
                && observation.status.is_none(),
            "invalid remote unloaded observation"
        );
        return Ok(observation);
    }
    ensure!(
        observation.thread_id == Some(thread),
        "remote observation returned a different thread"
    );
    ensure!(
        observation.reason.is_none()
            && observation.owner_verified == Some(false)
            && observation.proxy_generation.is_none()
            && observation.source.is_some()
            && observation
                .provider
                .as_deref()
                .is_some_and(|provider| !provider.trim().is_empty())
            && observation
                .cwd
                .as_deref()
                .is_some_and(|cwd| !cwd.trim().is_empty()),
        "invalid remote observation metadata"
    );
    Ok(observation)
}

fn valid_turn_id(value: &str) -> bool {
    !value.trim().is_empty() && value.len() <= 256 && !value.chars().any(char::is_control)
}

#[cfg(all(test, windows))]
#[path = "wsl_smoke.rs"]
mod wsl_smoke;

#[cfg(test)]
mod tests {
    use super::*;
    use bridge_domain::{DiscoveryCounts, DiscoveryHomeSource, DiscoverySchema, DiscoveryTarget};

    fn ssh(alias: &str, version: &str, digest: &str) -> Result<Remote> {
        Remote::ssh_target(alias, HelperTarget::LinuxX64, version, digest)
    }

    #[test]
    fn hello_must_match_the_selected_artifact_before_the_request() -> Result<()> {
        let targets = [
            HelperTarget::LinuxX64,
            HelperTarget::LinuxArm64,
            HelperTarget::MacosX64,
            HelperTarget::MacosArm64,
        ];
        for target in targets {
            let remote = Remote::ssh_target("host", target, "1.2.3", &"a".repeat(64))?;
            assert!(remote.helper_command().contains(target.uname()));
            for actual in targets {
                for version in ["1.2.3", "1.2.4"] {
                    let response = Response::Hello {
                        os: actual.platform().into(),
                        arch: actual.architecture().into(),
                        version: version.into(),
                    };
                    assert_eq!(
                        remote.validate_hello(&response).is_ok(),
                        actual == target && version == "1.2.3"
                    );
                }
            }
        }
        Ok(())
    }

    #[test]
    fn accepts_registered_login_aliases_but_rejects_options_and_whitespace() {
        let digest = "a".repeat(64);
        assert!(ssh("alice@build.example", "0.1.0", &digest).is_ok());
        assert!(ssh("saved-host", "0.1.0", &digest).is_ok());
        for alias in ["", "-oProxyCommand=bad", "build host", "build\nhost"] {
            assert!(ssh(alias, "0.1.0", &digest).is_err(), "accepted {alias:?}");
        }
    }

    #[test]
    fn helper_versions_are_shell_safe_and_versioned_caches_do_not_alias() {
        let digest = "a".repeat(64);
        for version in ["", "0.1", "01.2.3", "0.1.0; touch /tmp/x", "0.1.0\n"] {
            assert!(
                ssh("saved-host", version, &digest).is_err(),
                "accepted {version:?}"
            );
        }
        let remote = ssh("saved-host", "0.1.0", &digest).unwrap();
        let command = remote.helper_command();
        assert!(command.contains("codex-mobile-bridge/0.1.0-"));
        assert!(command.contains(&digest));
    }

    #[test]
    fn wsl_targets_bind_distribution_user_home_and_a_local_helper() -> anyhow::Result<()> {
        let root = tempfile::tempdir()?;
        let helper_path = root.path().join("bridge-remote");
        std::fs::write(&helper_path, b"helper")?;
        let remote = Remote::wsl(
            "Ubuntu",
            "alice",
            "/home/alice/.codex",
            &helper_path,
            "0.1.0",
            &"a".repeat(64),
        )?;
        assert!(matches!(
            remote.target,
            Target::Wsl {
                ref distribution,
                ref user,
                ref codex_home,
                ref helper,
            } if distribution == "Ubuntu"
                && user == "alice"
                && codex_home == "/home/alice/.codex"
                && helper == &helper_path
        ));
        Ok(())
    }

    #[test]
    fn wsl_targets_reject_option_injection_and_non_linux_homes() -> anyhow::Result<()> {
        let root = tempfile::tempdir()?;
        let helper = root.path().join("bridge-remote");
        std::fs::write(&helper, b"helper")?;
        for (distribution, user, home) in [
            ("-d", "alice", "/home/alice/.codex"),
            ("Ubuntu", "--user", "/home/alice/.codex"),
            ("Ubuntu", "alice\nwhoami", "/home/alice/.codex"),
            ("Ubuntu", "alice", "\\\\wsl.localhost\\Ubuntu\\home\\alice"),
        ] {
            assert!(
                Remote::wsl(distribution, user, home, &helper, "0.1.0", &"a".repeat(64)).is_err()
            );
        }
        Ok(())
    }

    #[cfg(windows)]
    #[test]
    fn packaged_wsl_helper_accepts_canonical_local_drive_paths_only() -> anyhow::Result<()> {
        for path in [
            r"C:\Program Files\Bridge 桌面\bridge-remote",
            r"\\?\C:\Program Files\Bridge 桌面\bridge-remote",
            "c:/Program Files/Bridge 桌面/bridge-remote",
        ] {
            assert_eq!(
                windows_path_to_wsl(Path::new(path))?,
                "/mnt/c/Program Files/Bridge 桌面/bridge-remote"
            );
        }
        for path in [
            r"\\server\share\bridge-remote",
            r"\\?\UNC\server\share\bridge-remote",
            r"\\.\C:\bridge-remote",
            r"\\?\GLOBALROOT\Device\HarddiskVolume1\bridge-remote",
            r"C:bridge-remote",
            r"1:\bridge-remote",
            r"C:\unsafe\..\bridge-remote",
            r"C:\bridge-remote:stream",
            r"C:\",
            "C:/bridge\nremote",
        ] {
            assert!(windows_path_to_wsl(Path::new(path)).is_err(), "{path:?}");
        }
        Ok(())
    }

    #[cfg(windows)]
    #[test]
    fn wsl_command_uses_fixed_exec_and_positional_values() -> anyhow::Result<()> {
        let root = tempfile::tempdir()?;
        let helper = root.path().join("bridge helper.exe");
        std::fs::write(&helper, b"helper")?;
        let remote = Remote::wsl(
            "Ubuntu",
            "alice",
            "/home/alice/.codex",
            helper.canonicalize()?,
            "0.1.0",
            &"a".repeat(64),
        )?;
        let command = remote.wsl_process()?;
        let args = command
            .as_std()
            .get_args()
            .map(|argument| argument.to_string_lossy().into_owned())
            .collect::<Vec<_>>();
        assert_eq!(
            args[0..7],
            [
                "--distribution",
                "Ubuntu",
                "--user",
                "alice",
                "--exec",
                "/bin/sh",
                "-c"
            ]
        );
        assert!(args[7].contains("export CODEX_HOME=\"$1\""));
        assert_eq!(args[8], "bridge-wsl-helper");
        assert_eq!(args[9], "/home/alice/.codex");
        assert!(args[10].starts_with("/mnt/"));
        assert_eq!(args[11], "a".repeat(64));
        assert_eq!(args[12], format!("0.1.0-{}", args[11]));
        assert!(!args[7].contains(&args[10]));
        assert!(!args[7].contains(&args[11]));
        Ok(())
    }

    #[test]
    fn ssh_invocation_disables_forwarding_and_host_key_learning() {
        let remote = ssh("saved-host", "0.1.0", &"a".repeat(64)).unwrap();
        let command = remote.helper_command();
        let process = remote.ssh_process(&command);
        let arguments = process.as_std().get_args().collect::<Vec<_>>();
        let arguments = arguments
            .iter()
            .map(|argument| argument.to_string_lossy())
            .collect::<Vec<_>>();
        for required in [
            "StrictHostKeyChecking=yes",
            "UpdateHostKeys=no",
            "ForwardAgent=no",
            "ClearAllForwardings=yes",
            "ControlMaster=no",
            "ControlPath=none",
            "PermitLocalCommand=no",
        ] {
            assert!(arguments.iter().any(|argument| argument == required));
        }
        assert!(
            !arguments
                .iter()
                .any(|argument| argument == "StrictHostKeyChecking=accept-new")
        );
    }

    #[test]
    fn remote_observation_requires_matching_thread_and_never_accepts_owner_proof() {
        let thread = Uuid::new_v4();
        let observation = SessionObservation {
            loaded: true,
            reason: None,
            thread_id: Some(Uuid::new_v4()),
            source: Some(bridge_domain::Source::Cli),
            provider: Some("openai".into()),
            cwd: Some("/remote/project".into()),
            proxy_generation: None,
            owner_verified: Some(false),
            status: Some("idle".into()),
        };
        assert!(validate_observation(thread, observation.clone()).is_err());
        let writable = SessionObservation {
            thread_id: Some(thread),
            owner_verified: Some(true),
            ..observation
        };
        assert!(validate_observation(thread, writable).is_err());
    }

    #[test]
    fn remote_active_turn_ids_are_bounded_and_unambiguous() {
        assert!(valid_turn_id("turn-current"));
        assert!(!valid_turn_id(""));
        assert!(!valid_turn_id(" \t"));
        assert!(!valid_turn_id("turn\ncurrent"));
        assert!(!valid_turn_id(&"x".repeat(257)));
    }

    fn diagnostics() -> DiscoveryDiagnostics {
        DiscoveryDiagnostics::completed(
            DiscoveryHomeSource::Provided,
            DiscoveryCounts {
                desktop: 2,
                cli: 1,
                ide: 0,
                other: 0,
                subagent: 0,
                visible: 2,
                archived: 1,
            },
            DiscoverySchema {
                originator: true,
                source: true,
                thread_source: true,
                rollout_path: true,
            },
            Some(DiscoveryTarget {
                found: true,
                origin: Some(DiscoveryOrigin::Cli),
                archived: Some(false),
                reason: DiscoveryReason::Readable,
                read: DiscoveryReadState::Ready,
            }),
        )
    }

    #[test]
    fn accepts_consistent_diagnostics_and_sanitized_store_failure() -> anyhow::Result<()> {
        assert_eq!(
            validate_discovery_diagnostics(diagnostics())?,
            diagnostics()
        );
        let unavailable = DiscoveryDiagnostics::unavailable(
            DiscoveryPhase::Store,
            DiscoveryReason::StoreReadFailed,
        );
        assert_eq!(
            validate_discovery_diagnostics(unavailable.clone())?,
            unavailable
        );
        Ok(())
    }

    #[test]
    fn rejects_inconsistent_or_unsanitized_diagnostics() {
        let mut invalid_counts = diagnostics();
        invalid_counts.counts.as_mut().unwrap().visible = 4;
        assert!(validate_discovery_diagnostics(invalid_counts).is_err());

        let mut invalid_target = diagnostics();
        invalid_target.target.as_mut().unwrap().read = DiscoveryReadState::Unavailable;
        assert!(validate_discovery_diagnostics(invalid_target).is_err());

        let invalid_failure = DiscoveryDiagnostics::unavailable(
            DiscoveryPhase::Ssh,
            DiscoveryReason::RemoteReadFailed,
        );
        assert!(validate_discovery_diagnostics(invalid_failure).is_err());

        for field in ["cwd", "path", "messages", "transcript"] {
            let mut value = serde_json::to_value(diagnostics()).unwrap();
            value[field] = serde_json::json!("private diagnostic data");
            assert!(serde_json::from_value::<DiscoveryDiagnostics>(value).is_err());
        }
    }
}
