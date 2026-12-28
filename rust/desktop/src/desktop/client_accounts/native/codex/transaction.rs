use super::super::{advance, pin_directory, reconcile};
use super::files::{AUTH, CONFIG, cleared, fingerprint};
use super::{
    CHANGED, Change, ClientProfiles, Hashes, Image, Journal, Review, Reviews, Selection, Snapshot,
    Stamp, UNKNOWN, live, scope,
};
use anyhow::{Context, Result, bail, ensure};
use bridge_codex::accounts::{DaemonDrain, LiveApi};
use bridge_storage::{
    AccountSwitchPhase as Phase, AccountSwitchReservation, AccountSwitchSnapshot as Receipt,
    ApiArchive, CodexSwitchBackup,
};
use serde::{Deserialize, Serialize};
use std::{fs::File, os::windows::fs::OpenOptionsExt, path::PathBuf};
use uuid::Uuid;
use windows_sys::Win32::Storage::FileSystem::{
    FILE_FLAG_DELETE_ON_CLOSE, FILE_FLAG_OPEN_REPARSE_POINT,
};
use zeroize::Zeroizing;

#[derive(Serialize, Deserialize)]
struct Restore {
    before: Image,
    after: Hashes,
    #[serde(default)]
    daemon: Option<[u8; 32]>,
    #[serde(default)]
    drain: bool,
}

pub(super) fn restore_image(
    journal: &Journal,
    key: [u8; 32],
    receipt: &Receipt,
    stamp: &Stamp,
    live: Option<&live::Review>,
) -> Result<Image> {
    let bytes = journal
        .codex_restore(key, receipt.request_id())?
        .context(UNKNOWN)?;
    let restore: Restore = serde_json::from_slice(&bytes).context(UNKNOWN)?;
    let before = restore.before.hashes();
    let after = restore.after;
    ensure!(
        fingerprint(key, before)? == receipt.source_fingerprint()
            && fingerprint(key, after)? == receipt.target_fingerprint(),
        UNKNOWN
    );
    let observed = stamp.hashes;
    if let Some(runtime) = live {
        ensure!(restore.daemon == Some(runtime.generation()?), UNKNOWN);
    }
    if restore.drain {
        ensure!(restore.daemon.is_some(), UNKNOWN);
        // Once stopping is possible, the original daemon must be gone before
        // an interrupted operation can be settled from native files alone.
        ensure!(
            live.is_none() || matches!(receipt.phase(), Phase::Reserved | Phase::Preflighted),
            super::STOPPED
        );
    } else if restore.daemon.is_some() {
        ensure!(
            before[CONFIG] == after[CONFIG] && (observed == before || observed == after),
            UNKNOWN
        );
    }
    let partial =
        observed[AUTH] == cleared() && [before[CONFIG], after[CONFIG]].contains(&observed[CONFIG]);
    ensure!(
        match receipt.phase() {
            Phase::Reserved | Phase::Preflighted => observed == before,
            Phase::Stopping | Phase::Interrupted => restore.drain && observed == before,
            Phase::Applying => observed == before || observed == after || partial,
            Phase::Verifying => observed == after,
            Phase::Restoring => observed == before || partial,
            _ => false,
        },
        UNKNOWN
    );
    Ok(restore.before)
}

pub(super) struct Guard<'a> {
    reviews: &'a Reviews,
    profiles: &'a ClientProfiles,
    entry: &'a str,
    receipts: &'a bridge_storage::Journal,
    key: [u8; 32],
    revision: &'a str,
    home: PathBuf,
    live: Option<&'a live::Review>,
    proxy: Option<u32>,
    _pin: File,
    _lock: File,
}

impl<'a> Guard<'a> {
    pub fn open(
        reviews: &'a Reviews,
        profiles: &'a ClientProfiles,
        entry: &'a str,
        receipts: &'a bridge_storage::Journal,
        key: [u8; 32],
        revision: &'a str,
        review: &'a Review,
    ) -> Result<Self> {
        let directory = profiles.account_home(entry)?;
        let pin = pin_directory(&directory)?;
        let home = PathBuf::from(&directory.canonical_path);
        let lock = File::options()
            .write(true)
            .create_new(true)
            .share_mode(0)
            .custom_flags(FILE_FLAG_DELETE_ON_CLOSE | FILE_FLAG_OPEN_REPARSE_POINT)
            .open(home.join(".bridge-codex-account.lock"))
            .context("Codex 接入正在更新")?;
        let guard = Self {
            reviews,
            profiles,
            entry,
            receipts,
            key,
            revision,
            home,
            live: review.live.as_deref(),
            proxy: None,
            _pin: pin,
            _lock: lock,
        };
        guard.check()?;
        ensure!(
            guard.reviews.selection_digest(key)? == review.selection
                && Snapshot::read(&guard.home)?.stamp == review.stamp,
            CHANGED
        );
        Ok(guard)
    }

    fn check(&self) -> Result<()> {
        ensure!(scope(self.profiles, self.entry)? == self.key, CHANGED);
        ApiArchive::read(&self.profiles.directory, self.key)?.require_revision(self.revision)?;
        if let Some(live) = self.live {
            ensure!(self.entry == "desktop", CHANGED);
            self.reviews
                .check_management(self.profiles, self.entry, self.receipts)?;
            return live.check(self.reviews, &self.home, self.proxy);
        }
        self.reviews
            .offline(self.profiles, self.entry, &self.home, self.receipts)
    }

    // No intermediate image may combine one provider's endpoint with another
    // provider's login. Recovery uses the same order in the opposite direction.
    fn write(&self, mut current: Snapshot, target: &Image) -> Result<()> {
        let desired = target.hashes();
        for (index, data) in [
            (AUTH, Some(b"{}".as_slice())),
            (CONFIG, target.get(CONFIG)),
            (AUTH, target.get(AUTH)),
        ] {
            if current.image.get(index) == data {
                continue;
            }
            let next = current.install(&self.home, index, data, || self.check())?;
            current = Snapshot::read(&self.home)?;
            ensure!(current.stamp == next, CHANGED);
            #[cfg(test)]
            super::tests::interrupt(&self.home, index, data);
        }
        self.check()?;
        ensure!(current.stamp.hashes == desired, UNKNOWN);
        Ok(())
    }

    fn settle(&self, request: Uuid) -> Result<bool> {
        ensure!(self.live.is_none(), UNKNOWN);
        self.check()?;
        let journal = &self.reviews.journal;
        let mut receipt = journal.current(request)?.context(UNKNOWN)?;
        let current = Snapshot::read(&self.home)?;
        let before = restore_image(journal, self.key, &receipt, &current.stamp, None)?;
        if receipt.phase() == Phase::Stopping {
            advance(journal, &receipt, Phase::Interrupted)?;
            receipt = journal.current(request)?.context(UNKNOWN)?;
        }
        if receipt.phase() == Phase::Interrupted {
            advance(journal, &receipt, Phase::Restoring)?;
            receipt = journal.current(request)?.context(UNKNOWN)?;
        }
        let observed = fingerprint(self.key, current.stamp.hashes)?;
        if observed == receipt.target_fingerprint() || observed == receipt.source_fingerprint() {
            reconcile(journal, &receipt, observed)?;
            return Ok(observed == receipt.target_fingerprint());
        }
        if receipt.phase() == Phase::Applying {
            advance(journal, &receipt, Phase::Restoring)?;
        }
        self.write(current, &before)?;
        let restored = Snapshot::read(&self.home)?;
        let pending = journal.current(request)?.context(UNKNOWN)?;
        reconcile(
            journal,
            &pending,
            fingerprint(self.key, restored.stamp.hashes)?,
        )?;
        Ok(false)
    }

    pub fn apply(
        mut self,
        request: Uuid,
        change: Change,
        review: &Review,
        drain_confirmed: bool,
    ) -> Result<()> {
        // This transaction lives on the existing blocking worker. A cancelled
        // window request must not drop its file lock while the RPC is in flight.
        let Some(live) = self.live else {
            ensure!(!drain_confirmed, CHANGED);
            return self.commit(request, change, review, None, false);
        };
        let handle = tokio::runtime::Handle::current();
        let api = handle.block_on(LiveApi::connect(&self.home, &live.owner))?;
        self.proxy = Some(api.proxy_pid());
        let result = self.commit(request, change, review, Some(&api), drain_confirmed);
        if self.proxy.is_some() {
            handle.block_on(api.close());
        }
        result
    }

    fn verify_live(&self, api: &LiveApi, stamp: &Stamp, require_idle: bool) -> Result<()> {
        let live = self.live.context(CHANGED)?;
        self.check()?;
        let current = Snapshot::read(&self.home)?;
        ensure!(current.stamp == *stamp, CHANGED);
        let login = live.login(&current.image)?;
        tokio::runtime::Handle::current().block_on(api.verify(
            &live.route,
            login.expected(),
            require_idle,
        ))?;
        self.check()?;
        ensure!(Snapshot::read(&self.home)?.stamp == *stamp, CHANGED);
        Ok(())
    }

    fn settle_live(&self, api: &LiveApi, request: Uuid) -> Result<()> {
        let journal = &self.reviews.journal;
        let receipt = journal.current(request)?.context(UNKNOWN)?;
        let current = Snapshot::read(&self.home)?;
        restore_image(journal, self.key, &receipt, &current.stamp, self.live)?;
        let observed = fingerprint(self.key, current.stamp.hashes)?;
        // A pre-image can still change after a transport failure. Settle it
        // only when this process has exited or dispatch never became possible.
        ensure!(
            observed == receipt.target_fingerprint()
                || matches!(receipt.phase(), Phase::Reserved | Phase::Preflighted),
            UNKNOWN
        );
        self.verify_live(api, &current.stamp, false)?;
        reconcile(journal, &receipt, observed)
    }

    fn commit(
        &mut self,
        request: Uuid,
        change: Change,
        review: &Review,
        api: Option<&LiveApi>,
        drain_confirmed: bool,
    ) -> Result<()> {
        if matches!(change, Change::Recover) {
            if let Some(api) = api {
                return self.settle_live(api, request).context(UNKNOWN);
            }
            self.settle(request).context(UNKNOWN)?;
            return Ok(());
        }
        let Change::Switch { id } = change else {
            bail!(CHANGED)
        };
        let journal = &self.reviews.journal;
        ensure!(!journal.has_unresolved()?, UNKNOWN);
        let archive = ApiArchive::read(&self.profiles.directory, self.key)?;
        archive.require_revision(self.revision)?;
        let current = Snapshot::read(&self.home)?;
        ensure!(current.stamp == review.stamp, CHANGED);
        let mut state = match Selection::read(journal, self.key)? {
            Some(state) => {
                ensure!(
                    state.applied == current.stamp.hashes
                        && (state.active_id != id
                            || state.saved != review.saved.rows.get(&id).copied()),
                    CHANGED
                );
                state
            }
            None => Selection {
                original: current.image.clone(),
                native_id: Uuid::new_v4().simple().to_string(),
                active_id: String::new(),
                applied: current.stamp.hashes,
                saved: None,
            },
        };
        let (target, selection) = if id == state.native_id {
            state.original.native()?;
            (state.original, None)
        } else {
            state.saved = review.saved.rows.get(&id).copied();
            let target = if let Some(binding) = state.saved {
                ensure!(self.entry == "desktop", CHANGED);
                review
                    .saved
                    .target(self.profiles, &state.original, &id, binding)
                    .context(CHANGED)?
            } else {
                state
                    .original
                    .api(archive.saved_connection(&id)?, archive.codex_model(&id)?)?
            };
            state.applied = target.hashes();
            state.active_id.clone_from(&id);
            (target, Some(Zeroizing::new(serde_json::to_vec(&state)?)))
        };
        let after = target.hashes();
        ensure!(after != current.stamp.hashes, "此接入已生效");
        let needs_drain = self.live.is_some_and(|live| {
            live.route.api().is_none()
                || selection.is_none()
                || after[CONFIG] != current.stamp.hashes[CONFIG]
        });
        ensure!(
            needs_drain == drain_confirmed,
            "请重新确认共享 CLI 服务的退出方式"
        );
        let drain = if needs_drain {
            let live = self.live.context(CHANGED)?;
            ensure!(live.can_drain, super::STOPPED);
            let drain = DaemonDrain::acquire(&self.home, &live.owner)?;
            self.verify_live(api.context(CHANGED)?, &review.stamp, true)?;
            Some(drain)
        } else {
            None
        };
        let login = if let Some(api) = api.filter(|_| !needs_drain) {
            let key = target.api_key()?;
            let previous = current.image.api_key()?;
            ensure!(key != previous, "此接入已生效");
            self.verify_live(api, &review.stamp, false)?;
            Some((api, previous, key))
        } else {
            None
        };
        let restore = Zeroizing::new(serde_json::to_vec(&Restore {
            before: current.image.clone(),
            after,
            daemon: self.live.map(live::Review::generation).transpose()?,
            drain: needs_drain,
        })?);
        self.check()?;
        ensure!(
            self.reviews.selection_digest(self.key)? == review.selection
                && Snapshot::read(&self.home)?.stamp == review.stamp,
            CHANGED
        );
        let reservation = journal.reserve_codex(
            request,
            &id,
            fingerprint(self.key, current.stamp.hashes)?,
            fingerprint(self.key, after)?,
            CodexSwitchBackup {
                scope: self.key,
                restore: &restore,
                selection: selection.as_ref().map(|bytes| bytes.as_slice()),
            },
        )?;
        ensure!(
            matches!(reservation, AccountSwitchReservation::Reserved),
            UNKNOWN
        );
        let pending = journal.current(request)?.context(UNKNOWN)?;
        advance(journal, &pending, Phase::Preflighted)?;
        let checkpoint = |phase| {
            self.check()?;
            ensure!(Snapshot::read(&self.home)?.stamp == review.stamp, CHANGED);
            let pending = journal.current(request)?.context(UNKNOWN)?;
            advance(journal, &pending, phase)
        };
        if let Some((api, previous, key)) = login {
            tokio::runtime::Handle::current().block_on(api.login(
                &self.live.context(UNKNOWN)?.route,
                &previous,
                &key,
                || checkpoint(Phase::Applying),
            ))?;
            #[cfg(all(test, target_arch = "x86_64"))]
            if super::tests::live::pause_after_login(&self.home) {
                bail!(UNKNOWN);
            }
            return self.settle_live(api, request).context(UNKNOWN);
        }
        if let Some(drain) = &drain {
            let api = api.context(CHANGED)?;
            self.verify_live(api, &review.stamp, true)?;
            drain.request(|| checkpoint(Phase::Stopping))?;
            tokio::runtime::Handle::current().block_on(api.close());
            self.proxy = None;
            self.live = None;
            #[cfg(all(test, target_arch = "x86_64"))]
            if self.home.join("fixture-interrupt-after-drain").is_file() {
                bail!(UNKNOWN);
            }
            self.check()?;
            ensure!(Snapshot::read(&self.home)?.stamp == review.stamp, CHANGED);
            if let Some(binding) = review.saved.rows.get(&id) {
                let prior = Selection::read(journal, self.key)?;
                let original = prior
                    .as_ref()
                    .map_or(&current.image, |state| &state.original);
                let checked = review
                    .saved
                    .target(self.profiles, original, &id, *binding)?;
                ensure!(checked.hashes() == after, CHANGED);
            }
            let stopped = journal.current(request)?.context(UNKNOWN)?;
            advance(journal, &stopped, Phase::Applying)?;
        } else {
            checkpoint(Phase::Applying)?;
        }
        let result = self.write(current, &target);
        if !self.settle(request).context(UNKNOWN)? {
            result.context("切换未完成，已恢复原接入")?;
            bail!(UNKNOWN);
        }
        Ok(())
    }
}
