use super::super::super::{
    ApiArchive, ClientProfiles, Target,
    native::{Staged, UNKNOWN, identity, observed_phase, pin_directory, reconcile, set_field},
};
use super::{
    AMBIGUOUS, CHANGED, ClientApiProtocol, Document, Index, MAX_BYTES, MAX_ENTRIES, Owner, Review,
    SELECTOR_LIMIT, Snapshot,
};
use anyhow::{Context, Result, bail, ensure};
use bridge_storage::{
    AccountSwitchJournal as Journal, AccountSwitchPhase as Phase, AccountSwitchReservation,
    AccountSwitchSnapshot, unique_json_object,
};
use serde::{Deserialize, Serialize};
use serde_json::value::RawValue;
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

const LOCK: &str = ".bridge-claude-api.lock";

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
struct Gateway<'a> {
    inference_provider: &'static str,
    inference_gateway_base_url: &'a str,
    inference_gateway_api_key: &'a str,
    inference_gateway_auth_scheme: &'static str,
    inference_credential_kind: &'static str,
    inference_models: &'a [String],
}

fn select(doc: &Document, id: Uuid, name: &str, imported: bool) -> Result<Vec<u8>> {
    let text = doc.text()?;
    let index = Index::parse(text)?;
    let mut exists = false;
    for entry in &index.entries {
        let fields = unique_json_object(entry.get())?;
        let existing: Uuid = serde_json::from_str(fields.get("id").context(AMBIGUOUS)?.get())?;
        if existing == id {
            exists = true;
            break;
        }
    }
    ensure!(!imported || exists, CHANGED);
    let mut next = set_field(text, "appliedId", &serde_json::to_string(&id)?)?;
    if !exists {
        ensure!(index.entries.len() < MAX_ENTRIES, "Claude 配置库已满");
        let added = serde_json::value::to_raw_value(&serde_json::json!({"id":id,"name":name}))?;
        let mut entries: Vec<&RawValue> = index.entries;
        entries.push(&added);
        next = set_field(&next, "entries", &serde_json::to_string(&entries)?)?;
    }
    Index::parse(&next)?;
    ensure!(next.len() <= MAX_BYTES as usize, AMBIGUOUS);
    Ok(next.into_bytes())
}

fn selector(doc: &Document) -> Result<Vec<u8>> {
    let text = doc.text()?;
    let value = set_field(text, "deploymentMode", r#""3p""#)?;
    ensure!(value.len() <= SELECTOR_LIMIT as usize, AMBIGUOUS);
    Ok(value.into_bytes())
}

// A new entry is installed without clobbering existing files. Imported
// entries remain immutable, including all native model attributes.
struct Plan {
    id: Uuid,
    gateway: Document,
    selectors: [Vec<u8>; 3],
}

impl Plan {
    fn new(owner: &Owner, before: &Snapshot, archive: &ApiArchive, row: &str) -> Result<Self> {
        let (name, connection, settings) = archive.saved_client_api(row)?;
        let scheme = match settings.protocol {
            ClientApiProtocol::ClaudeKey => "x-api-key",
            ClientApiProtocol::ClaudeBearer => "bearer",
            _ => bail!(CHANGED),
        };
        let id = match &settings.library {
            Some(source) => source.id,
            None => Uuid::parse_str(row)?, // API archives predating native application
        };
        let imported = settings.library.as_ref().and_then(|s| s.imported_digest);
        let mut gateway = Document::read(&owner.entry(id), MAX_BYTES)?;
        if let Some(digest) = imported {
            ensure!(gateway.digest() == Some(digest), CHANGED);
        } else {
            let expected = Zeroizing::new(serde_json::to_vec(&Gateway {
                inference_provider: "gateway",
                inference_gateway_base_url: &connection.base_url,
                inference_gateway_api_key: &connection.key,
                inference_gateway_auth_scheme: scheme,
                inference_credential_kind: "static",
                inference_models: &settings.models,
            })?);
            ensure!(gateway.file.is_none() || gateway.bytes == expected, CHANGED);
            gateway.bytes = expected;
        }
        let [meta, third, primary] = &before.documents;
        let selectors = [
            select(meta, id, &name, imported.is_some())?,
            selector(third)?,
            selector(primary)?,
        ];
        Ok(Self {
            id,
            gateway,
            selectors,
        })
    }
}

// The restore record never supplies a path. Resolve the registered instance
// again and compare object IDs before every file operation.
#[derive(Serialize, Deserialize)]
pub(super) struct Restore {
    binding: [u8; 32],
    before: [Option<Zeroizing<Vec<u8>>>; 3],
    after: [[u8; 32]; 3],
    gateway: Uuid,
    gateway_digest: [u8; 32],
    created: bool,
}

fn binding(owner: &Owner) -> Result<[u8; 32]> {
    let objects: Vec<_> = owner
        .directories
        .iter()
        .map(|directory| (&directory.canonical_path, &directory.object_id))
        .collect();
    Ok(Sha256::digest(serde_json::to_vec(&(
        owner.scope,
        &owner.official.object_id,
        objects,
    ))?)
    .into())
}

impl Restore {
    fn new(owner: &Owner, before: &Snapshot, plan: &Plan) -> Result<Self> {
        Ok(Self {
            binding: binding(owner)?,
            before: before
                .documents
                .each_ref()
                .map(|doc| doc.file.map(|_| doc.bytes.clone())),
            after: plan
                .selectors
                .each_ref()
                .map(|data| Sha256::digest(data).into()),
            gateway: plan.id,
            gateway_digest: Sha256::digest(&*plan.gateway.bytes).into(),
            created: plan.gateway.file.is_none(),
        })
    }

    fn original(&self, i: usize) -> Option<[u8; 32]> {
        self.before[i]
            .as_ref()
            .map(|data| Sha256::digest(&**data).into())
    }

    fn valid_state(
        &self,
        owner: &Owner,
        snapshot: &Snapshot,
        receipt: &AccountSwitchSnapshot,
    ) -> Result<()> {
        ensure!(self.binding == binding(owner)?, UNKNOWN);
        // Installation publishes in order and rollback undoes the same prefix.
        // An arbitrary mixture of known bytes can still be an external edit.
        let mut original_seen = false;
        for (i, doc) in snapshot.documents.iter().enumerate() {
            let digest = doc.digest();
            let original = self.original(i);
            if digest == original {
                original_seen |= original != Some(self.after[i]);
            } else {
                ensure!(!original_seen && digest == Some(self.after[i]), UNKNOWN);
            }
        }
        // Reconstruct the source fingerprint before touching the selectors.
        // While the new entry is selected the old one may have changed on disk.
        let old_id = match &self.before[0] {
            Some(data) => {
                let text = std::str::from_utf8(data)?;
                Index::parse(text.trim_start_matches('\u{feff}'))?.applied_id
            }
            None => None,
        };
        let original_gateway = old_id
            .map(|id| {
                Document::read(&owner.entry(id), MAX_BYTES)?
                    .digest()
                    .context(UNKNOWN)
            })
            .transpose()?;
        let prior = std::array::from_fn(|i| self.original(i));
        ensure!(
            Snapshot::fingerprint(owner, prior, original_gateway)? == receipt.source_fingerprint(),
            UNKNOWN
        );
        ensure!(
            Snapshot::fingerprint(owner, self.after.map(Some), Some(self.gateway_digest))?
                == receipt.target_fingerprint(),
            UNKNOWN
        );
        let gateway = Document::read(&owner.entry(self.gateway), MAX_BYTES)?;
        ensure!(
            gateway.digest() == Some(self.gateway_digest)
                || (self.created
                    && gateway.file.is_none()
                    && snapshot.digest(owner)? == receipt.source_fingerprint()),
            UNKNOWN
        );
        Ok(())
    }
}

struct Guard<'a> {
    owner: Owner,
    target: &'a Target,
    profiles: &'a ClientProfiles,
    _lock: File,
    _pins: Vec<File>,
}

impl<'a> Guard<'a> {
    fn new(review: &Review, target: &'a Target, profiles: &'a ClientProfiles) -> Result<Self> {
        let owner = &review.owner;
        let mut pins = vec![pin_directory(&owner.official)?];
        let path = Path::new(&owner.official.canonical_path).join(LOCK);
        let lock = File::options()
            .write(true)
            .create_new(true)
            .share_mode(0)
            .custom_flags(FILE_FLAG_OPEN_REPARSE_POINT | FILE_FLAG_DELETE_ON_CLOSE)
            .open(path)
            .context("Claude Desktop 接入正在更新")?;
        review.verify(target, profiles)?;
        let parent = owner.third_party.parent().context(CHANGED)?;
        for (i, path) in [parent, owner.third_party.as_path(), &owner.library()]
            .into_iter()
            .enumerate()
        {
            if i >= owner.directories.len() {
                fs::create_dir(path)?;
            }
            let dir = super::directory_identity(path)?;
            ensure!(
                owner
                    .directories
                    .get(i)
                    .is_none_or(|expected| expected == &dir),
                CHANGED
            );
            pins.push(pin_directory(&dir)?);
        }
        let ready = Owner::stopped(target, profiles)?;
        ensure!(
            ready.official == owner.official
                && ready.scope == owner.scope
                && ready.images == owner.images
                && ready.third_party == owner.third_party
                && ready.directories.len() == 3,
            CHANGED
        );
        Ok(Self {
            owner: ready,
            target,
            profiles,
            _lock: lock,
            _pins: pins,
        })
    }
    fn read(&self) -> Result<Snapshot> {
        ensure!(
            Owner::stopped(self.target, self.profiles)? == self.owner,
            CHANGED
        );
        Snapshot::read(&self.owner)
    }
    fn archive(&self, revision: &str) -> Result<ApiArchive> {
        let archive = ApiArchive::read(&self.profiles.directory, self.owner.scope)?;
        archive.require_revision(revision)?;
        Ok(archive)
    }
    fn apply(
        &self,
        plan: &Plan,
        restore: &Restore,
        before: &Snapshot,
        revision: &str,
    ) -> Result<()> {
        let mut identities = before.identities();
        let mut original = before.documents.each_ref().map(Document::digest);
        let entry = self.owner.entry(plan.id);
        let mut gateway_identity = plan.gateway.file;
        if plan.gateway.file.is_none() {
            let stage = Staged::new(&self.owner.library(), &plan.gateway.bytes)?;
            self.archive(revision)?;
            ensure!(self.read()?.identities() == identities, CHANGED);
            stage.install(&entry, false)?;
            #[cfg(test)]
            interrupt_at("gateway");
            gateway_identity = identity(&entry)?;
        }
        for (i, path) in self.owner.paths().iter().enumerate() {
            if original[i] == Some(restore.after[i]) {
                continue;
            }
            let next = Staged::new(path.parent().context(CHANGED)?, &plan.selectors[i])?;
            self.archive(revision)?;
            let current = self.read()?;
            ensure!(
                current.identities() == identities
                    && current.documents.each_ref().map(Document::digest) == original,
                CHANGED
            );
            let gateway = Document::read(&entry, MAX_BYTES)?;
            ensure!(
                gateway.file == gateway_identity
                    && gateway.digest() == Some(restore.gateway_digest),
                CHANGED
            );
            next.install(path, original[i].is_some())?;
            #[cfg(test)]
            interrupt_at(["metadata", "third", "primary"][i]);
            identities[i] = identity(path)?;
            original[i] = Some(restore.after[i]);
            if i == 0 {
                identities[3] = gateway_identity;
            }
        }
        Ok(())
    }
}

pub(super) fn check_recovery(
    owner: &Owner,
    snapshot: &Snapshot,
    journal: &Journal,
    receipt: &AccountSwitchSnapshot,
) -> Result<Option<Restore>> {
    let observed = snapshot.digest(owner)?;
    let Some(bytes) = journal.claude_restore(receipt.request_id())? else {
        // Reservation may have committed just before saving the backup.
        ensure!(
            receipt.phase() == Phase::Reserved && observed == receipt.source_fingerprint(),
            UNKNOWN
        );
        return Ok(None);
    };
    let restore: Restore = serde_json::from_slice(&bytes).context(UNKNOWN)?;
    restore.valid_state(owner, snapshot, receipt)?;
    if observed == receipt.target_fingerprint()
        || matches!(receipt.phase(), Phase::Reserved | Phase::Preflighted)
    {
        observed_phase(receipt, observed)?;
        return Ok(None);
    }
    ensure!(
        matches!(receipt.phase(), Phase::Applying | Phase::Restoring),
        UNKNOWN
    );
    Ok(Some(restore))
}

fn recover(guard: &Guard<'_>, journal: &Journal, receipt: &AccountSwitchSnapshot) -> Result<bool> {
    let owner = &guard.owner;
    let snapshot = guard.read()?;
    let request = receipt.request_id();
    let Some(restore) = check_recovery(owner, &snapshot, journal, receipt)? else {
        let observed = snapshot.digest(owner)?;
        reconcile(journal, receipt, observed)?;
        return Ok(observed == receipt.target_fingerprint());
    };
    if receipt.phase() == Phase::Applying {
        journal.advance(
            request,
            receipt.target_id(),
            receipt.source_fingerprint(),
            receipt.target_fingerprint(),
            Phase::Applying,
            Phase::Restoring,
        )?;
    }
    for (i, path) in owner.paths().iter().enumerate().rev() {
        let current = guard.read()?;
        restore.valid_state(owner, &current, receipt)?;
        let doc = &current.documents[i];
        if doc.digest() == restore.original(i) {
            continue;
        }
        let staged = restore.before[i]
            .as_ref()
            .map(|data| Staged::new(path.parent().context(UNKNOWN)?, data))
            .transpose()?;
        ensure!(identity(path)? == doc.file, UNKNOWN);
        if let Some(staged) = staged {
            staged.install(path, true)?;
        } else {
            fs::remove_file(path)?;
        }
        #[cfg(test)]
        interrupt_at("rollback");
    }
    let previous = guard.read()?;
    restore.valid_state(owner, &previous, receipt)?;
    ensure!(
        previous.digest(owner)? == receipt.source_fingerprint(),
        UNKNOWN
    );
    if restore.created {
        let path = owner.entry(restore.gateway);
        let gateway = Document::read(&path, MAX_BYTES)?;
        if gateway.file.is_some() {
            ensure!(
                gateway.digest() == Some(restore.gateway_digest)
                    && identity(&path)? == gateway.file,
                UNKNOWN
            );
            fs::remove_file(path)?;
        }
    }
    let pending = journal.current(request)?.context(UNKNOWN)?;
    reconcile(journal, &pending, guard.read()?.digest(owner)?)?;
    Ok(false)
}

pub(super) fn resume(
    review: &Review,
    target: &Target,
    profiles: &ClientProfiles,
    revision: &str,
    request: Uuid,
) -> Result<ApiArchive> {
    let _write = profiles.directory.lock()?;
    let journal = Journal::open(&profiles.directory)?;
    let receipt = journal.current(request)?.context(UNKNOWN)?;
    let archive = ApiArchive::read(&profiles.directory, review.owner.scope)?;
    archive.require_revision(revision)?;
    let snapshot = review.verify(target, profiles)?;
    check_recovery(&review.owner, &snapshot, &journal, &receipt)?;
    let guard = Guard::new(review, target, profiles)?;
    recover(&guard, &journal, &receipt).context(UNKNOWN)?;
    Ok(archive)
}

pub(super) fn switch(
    review: &Review,
    target: &Target,
    profiles: &ClientProfiles,
    revision: &str,
    request: Uuid,
    id: &str,
) -> Result<ApiArchive> {
    let _write = profiles.directory.lock()?;
    let journal = Journal::open(&profiles.directory)?;
    ensure!(!journal.has_unresolved()?, UNKNOWN);
    let archive = ApiArchive::read(&profiles.directory, review.owner.scope)?;
    archive.require_revision(revision)?;
    let before = review.verify(target, profiles)?;
    ensure!(
        !before
            .current()?
            .is_some_and(|c| c.matches(&archive).iter().any(|old| old == id)),
        "此 API 已在使用"
    );
    let plan = Plan::new(&review.owner, &before, &archive, id)?;
    let guard = Guard::new(review, target, profiles)?;
    let owner = &guard.owner;
    let restore = Restore::new(owner, &before, &plan)?;
    let expected =
        Snapshot::fingerprint(owner, restore.after.map(Some), Some(restore.gateway_digest))?;
    ensure!(expected != review.digest, CHANGED);
    let verify = || -> Result<()> {
        guard.archive(revision)?;
        let snapshot = guard.read()?;
        ensure!(
            snapshot.identities() == review.identities && snapshot.digest(owner)? == review.digest,
            CHANGED
        );
        ensure!(
            identity(&owner.entry(plan.id))? == plan.gateway.file,
            CHANGED
        );
        Ok(())
    };
    verify()?;
    let backup = Zeroizing::new(serde_json::to_vec(&restore)?);
    ensure!(
        matches!(
            journal.reserve(request, id, review.digest, expected)?,
            AccountSwitchReservation::Reserved
        ),
        "此操作已提交，请刷新状态"
    );
    let advance = |from, to| journal.advance(request, id, review.digest, expected, from, to);
    if let Err(error) = journal.save_claude_restore(request, &backup) {
        advance(Phase::Reserved, Phase::Failed)?;
        return Err(error);
    }
    advance(Phase::Reserved, Phase::Preflighted)?;
    if verify().is_err() {
        advance(Phase::Preflighted, Phase::Failed)?;
        bail!(CHANGED);
    }
    advance(Phase::Preflighted, Phase::Applying)?;
    let applied = guard.apply(&plan, &restore, &before, revision);
    let receipt = journal.current(request)?.context(UNKNOWN)?;
    if !recover(&guard, &journal, &receipt).context(UNKNOWN)? {
        applied.context("未能应用 Claude Desktop 接入，已恢复原配置")?;
        bail!(UNKNOWN);
    }
    let active = guard.read()?.current()?.context(UNKNOWN)?;
    let verified = guard.archive(revision)?;
    ensure!(active.matches(&verified).iter().any(|v| v == id), UNKNOWN);
    Ok(verified)
}

// Only the isolated Windows test executable uses these abrupt exits. No
// destructors run, so recovery has to use the actual SQLite and on-disk state.
#[cfg(test)]
fn interrupt_at(point: &str) {
    if std::env::var("CMB_CLAUDE_INTERRUPT").as_deref() == Ok(point) {
        std::process::exit(71);
    }
}
