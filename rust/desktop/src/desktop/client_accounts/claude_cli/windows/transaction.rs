use super::{
    ApiArchive, ApiArchiveChange, CHANGED, Change, ClaudeCliStore, ClientApiProtocol, Directory,
    FILE, Review, Settings, SyncTarget, UNKNOWN,
    native::{Staged, identity, pin_directory, reconcile},
    selection,
};
use anyhow::{Context, Result, bail, ensure};
use bridge_storage::{
    AccountSwitchJournal as Journal, AccountSwitchPhase as Phase, AccountSwitchReservation,
    AccountSwitchSnapshot as Receipt, ApiDraft, ClientApiSettings,
};
use sha2::{Digest, Sha256};
use std::{
    fs::{self, File},
    os::windows::fs::OpenOptionsExt,
    path::Path,
};
use uuid::Uuid;
use windows_sys::Win32::Storage::FileSystem::{
    FILE_FLAG_DELETE_ON_CLOSE, FILE_FLAG_OPEN_REPARSE_POINT,
};
use zeroize::Zeroizing;

struct Guard<'a> {
    directory: &'a Directory,
    home: &'a Path,
    review: &'a Review,
    store: ClaudeCliStore,
    journal: Journal,
    _pin: File,
    _writer: File,
}

impl<'a> Guard<'a> {
    fn open(review: &'a Review, home: &'a Path, directory: &'a Directory) -> Result<Self> {
        let pin = pin_directory(&review.owner.home)?;
        let writer = File::options()
            .write(true)
            .create_new(true)
            .share_mode(0)
            .custom_flags(FILE_FLAG_OPEN_REPARSE_POINT | FILE_FLAG_DELETE_ON_CLOSE)
            .open(home.join(".bridge-claude-cli.lock"))
            .context("Claude Code 接入正在更新")?;
        let guard = Self {
            directory,
            home,
            review,
            store: ClaudeCliStore::from_environment(),
            journal: Journal::open(directory)?,
            _pin: pin,
            _writer: writer,
        };
        guard.verify_source()?;
        Ok(guard)
    }

    fn verify_source(&self) -> Result<Settings> {
        self.store
            .verify_account_idle(&self.review.owner.executable)?;
        self.review.verify(self.home)
    }

    fn archive(&self, revision: &str) -> Result<ApiArchive> {
        let archive = ApiArchive::read(self.directory, self.review.owner.scope)?;
        archive.require_revision(revision)?;
        Ok(archive)
    }

    fn verify_auth(&self, method: Option<&str>) -> Result<()> {
        #[cfg(test)]
        let method = if std::env::var("CMB_TEST_WINDOWS_CLAUDE_CLI").as_deref() == Ok("refuse") {
            Some("unexpected-fixture-method")
        } else {
            method
        };
        let control = tempfile::tempdir()?;
        tokio::runtime::Handle::current()
            .block_on(self.store.verify_account_auth(
                &self.review.owner.executable,
                method,
                control.path(),
            ))
            .context("Claude Code 未确认所选接入")
    }

    fn capture(&self, revision: &str, name: String, settings: Settings) -> Result<ApiArchive> {
        let change = ApiArchiveChange::SaveClaudeCliNative {
            name,
            environment: settings.env,
        };
        ApiArchive::update(
            self.directory,
            self.review.owner.scope,
            revision,
            change,
            || {
                ensure!(!self.journal.has_unresolved()?, UNKNOWN);
                self.verify_source()?;
                Ok(())
            },
        )
    }

    fn observe(&self, revision: &str) -> Result<(Settings, [u8; 32])> {
        self.archive(revision)?;
        self.store
            .verify_account_idle(&self.review.owner.executable)?;
        let settings = Settings::read(self.home)?;
        let owner = &self.review.owner;
        ensure!(super::Owner::capture(self.home)? == *owner, CHANGED);
        let digest = owner.fingerprint(revision, settings.document.digest())?;
        Ok((settings, digest))
    }

    // Recovery only checks the exact result or restores the sealed original.
    // No entry point can dispatch the target a second time.
    fn settle(&self, archive: &ApiArchive, receipt: &Receipt) -> Result<bool> {
        let revision = archive.revision();
        let (settings, observed) = self.observe(revision)?;
        let source = receipt.source_fingerprint();
        let target = receipt.target_fingerprint();
        let request = receipt.request_id();
        if observed == source {
            reconcile(&self.journal, receipt, observed)?;
            return Ok(false);
        }
        ensure!(
            observed == target
                && matches!(
                    receipt.phase(),
                    Phase::Applying | Phase::Verifying | Phase::Restoring
                ),
            UNKNOWN
        );
        let (expected, method) = selection(archive, receipt.target_id())?;
        ensure!(settings.env == expected, UNKNOWN);
        if receipt.phase() != Phase::Restoring && self.verify_auth(method).is_ok() {
            ensure!(self.observe(revision)?.1 == target, UNKNOWN);
            reconcile(&self.journal, receipt, target)?;
            return Ok(true);
        }
        let backup = self.journal.claude_restore(request)?.context(UNKNOWN)?;
        let (&present, original) = backup.split_first().context(UNKNOWN)?;
        ensure!(
            present == 1 || (present == 0 && original.is_empty()),
            UNKNOWN
        );
        let digest = (present == 1).then(|| Sha256::digest(original).into());
        ensure!(
            self.review.owner.fingerprint(revision, digest)? == source,
            UNKNOWN
        );
        if receipt.phase() != Phase::Restoring {
            self.journal.advance(
                request,
                receipt.target_id(),
                source,
                target,
                receipt.phase(),
                Phase::Restoring,
            )?;
        }
        let path = self.home.join(FILE);
        let staged = (present == 1)
            .then(|| Staged::new(self.home, original))
            .transpose()?;
        let (current, state) = self.observe(revision)?;
        ensure!(
            state == target
                && current.document.file == settings.document.file
                && identity(&path)? == current.document.file,
            UNKNOWN
        );
        if let Some(staged) = staged {
            staged.install(&path, true)?;
        } else {
            fs::remove_file(&path)?;
        }
        ensure!(self.observe(revision)?.1 == source, UNKNOWN);
        self.journal.advance(
            request,
            receipt.target_id(),
            source,
            target,
            Phase::Restoring,
            Phase::Restored,
        )?;
        Ok(false)
    }

    fn select(
        &self,
        request: Uuid,
        id: &str,
        mut archive: ApiArchive,
        verify_origin: impl Fn() -> Result<()>,
    ) -> Result<ApiArchive> {
        let current = self.verify_source()?;
        let (expected, _) = selection(&archive, id)?;
        ensure!(current.env != expected, CHANGED);
        if current.active(&archive).is_empty() && current.env != Default::default() {
            ensure!(
                archive.claude_cli_native().is_none(),
                "原生设置已变化，请先保存当前原生接入"
            );
            self.verify_auth(None)?;
            verify_origin()?;
            archive = self.capture(archive.revision(), "本机原生接入".into(), current)?;
        }
        self.switch(request, id, &archive, verify_origin)?;
        Ok(archive)
    }

    fn switch(
        &self,
        request: Uuid,
        id: &str,
        archive: &ApiArchive,
        verify_origin: impl Fn() -> Result<()>,
    ) -> Result<()> {
        let revision = archive.revision();
        let _lock = self.directory.lock()?;
        ensure!(!self.journal.has_unresolved()?, UNKNOWN);
        let (selected, _) = selection(archive, id)?;
        let before = self.verify_source()?;
        ensure!(before.env != selected, "此接入已在使用");
        let bytes = before.merged(&selected)?;
        let source = self
            .review
            .owner
            .fingerprint(revision, self.review.digest)?;
        let target = self
            .review
            .owner
            .fingerprint(revision, Some(Sha256::digest(&*bytes).into()))?;
        let staged = Staged::new(self.home, &bytes)?;
        let mut backup = Zeroizing::new(vec![u8::from(before.document.file.is_some())]);
        backup.extend_from_slice(&before.document.bytes);
        self.archive(revision)?;
        self.verify_source()?;
        verify_origin()?;
        ensure!(
            matches!(
                self.journal.reserve(request, id, source, target)?,
                AccountSwitchReservation::Reserved
            ),
            CHANGED
        );
        let advance = |from, to| self.journal.advance(request, id, source, target, from, to);
        if let Err(error) = self.journal.save_claude_restore(request, &backup) {
            advance(Phase::Reserved, Phase::Failed)?;
            return Err(error);
        }
        advance(Phase::Reserved, Phase::Preflighted)?;
        if self.archive(revision).is_err()
            || self.verify_source().is_err()
            || staged.verify().is_err()
        {
            advance(Phase::Preflighted, Phase::Failed)?;
            bail!(CHANGED);
        }
        advance(Phase::Preflighted, Phase::Applying)?;
        let applied = staged.install(&self.home.join(FILE), before.document.file.is_some());
        #[cfg(test)]
        if applied.is_ok() && std::env::var("CMB_TEST_WINDOWS_CLAUDE_CLI").as_deref() == Ok("crash")
        {
            std::process::exit(71);
        }
        let receipt = self.journal.current(request)?.context(UNKNOWN)?;
        if !self.settle(archive, &receipt).context(UNKNOWN)? {
            applied.context("无法应用 Claude Code 接入")?;
            bail!("Claude Code 未确认所选认证方式，已恢复原设置");
        }
        Ok(())
    }
}

impl SyncTarget {
    pub(in crate::desktop::client_accounts) fn apply(
        &self,
        directory: &Directory,
        desktop: &ApiArchive,
        id: &str,
        verify_origin: impl Fn() -> Result<()>,
    ) -> Result<()> {
        let guard = Guard::open(&self.review, &self.home, directory)?;
        let mut archive = guard.archive(&self.revision)?;
        verify_origin()?;
        let (name, connection, settings) = desktop.saved_client_api(id)?;
        let protocol = match settings.protocol {
            ClientApiProtocol::ClaudeKey => ClientApiProtocol::ClaudeCliKey,
            ClientApiProtocol::ClaudeBearer => ClientApiProtocol::ClaudeCliBearer,
            _ => bail!(CHANGED),
        };
        let models = settings.models.into_iter().take(1).collect::<Vec<_>>();
        let matches = |archive: &ApiArchive| {
            archive.matching_client_ids(&connection.base_url, &connection.key, protocol, &models)
        };
        let mut ids = matches(&archive);
        if ids.is_empty() {
            let change = ApiArchiveChange::SaveClientApi {
                name,
                draft: ApiDraft {
                    id: None,
                    base_url: connection.base_url.clone(),
                    api_key: connection.key.clone(),
                },
                settings: ClientApiSettings {
                    protocol,
                    models: models.clone(),
                    library: None,
                },
            };
            archive = ApiArchive::update(
                directory,
                self.review.owner.scope,
                &self.revision,
                change,
                || {
                    guard.verify_source()?;
                    verify_origin()
                },
            )?;
            ids = matches(&archive);
        }
        let [selected] = ids.as_slice() else {
            bail!(CHANGED)
        };
        let (expected, method) = selection(&archive, selected)?;
        if guard.verify_source()?.env == expected {
            // Do not rewrite settings or create a switch receipt for a no-op.
            guard.verify_auth(method)?;
            guard.archive(archive.revision())?;
            guard.verify_source()?;
            return verify_origin();
        }
        guard.select(Uuid::new_v4(), selected, archive, verify_origin)?;
        Ok(())
    }
}

pub(super) fn apply(
    review: Review,
    home: &Path,
    directory: &Directory,
    revision: &str,
    request: Uuid,
    change: Change,
) -> Result<ApiArchive> {
    let guard = Guard::open(&review, home, directory)?;
    let archive = guard.archive(revision)?;
    if matches!(change, Change::Recover) {
        let _lock = directory.lock()?;
        let receipt = guard.journal.current(request)?.context(UNKNOWN)?;
        guard.settle(&archive, &receipt)?;
        return Ok(archive);
    }
    ensure!(!guard.journal.has_unresolved()?, UNKNOWN);
    match change {
        Change::Import { name } => {
            let current = guard.verify_source()?;
            ensure!(
                current.active(&archive).is_empty()
                    || archive
                        .claude_cli_native()
                        .is_some_and(|row| row.environment == current.env),
                "当前使用已保存的 API 接入"
            );
            guard.verify_auth(None)?;
            guard.capture(revision, name, current)
        }
        Change::Switch { id } => guard.select(request, &id, archive, || Ok(())),
        Change::Recover => unreachable!(),
    }
}
