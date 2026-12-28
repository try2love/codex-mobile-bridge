use super::{
    LIMIT, STORE, native::NativeFiles, open_directory, open_store, pinned, same_directory, snapshot,
};
use anyhow::{Context, Result, ensure};
use bridge_domain::WslProvider;
use serde_json::{Value, json};
use std::{
    fs::{self, File, OpenOptions},
    io::Write,
    os::unix::fs::{DirBuilderExt, MetadataExt, OpenOptionsExt},
    path::Path,
};
use zeroize::Zeroizing;

// The directory lock serializes first creation. Keep the original flock file
// locked too, so older clients and the Rust helper cannot write concurrently.
pub(super) struct Transaction<'a> {
    pub home: &'a File,
    pub directory: &'a Path,
    pub provider: WslProvider,
    store: File,
    lock: File,
    revision: String,
}

impl<'a> Transaction<'a> {
    pub fn begin(
        home: &'a File,
        directory: &'a Path,
        provider: WslProvider,
        revision: String,
    ) -> Result<(Self, Value)> {
        home.try_lock()?;
        ensure!(
            snapshot(home, provider)?.1 == revision,
            "stale account store"
        );
        let store = if let Some(store) = open_store(home)? {
            store
        } else {
            fs::DirBuilder::new()
                .mode(0o700)
                .create(pinned(home).join(STORE))?;
            home.sync_all()?;
            open_store(home)?.context("missing account store")?
        };
        let lock = OpenOptions::new()
            .read(true)
            .write(true)
            .create(true)
            .truncate(false)
            .mode(0o600)
            .custom_flags(libc::O_NOFOLLOW | libc::O_NONBLOCK)
            .open(pinned(&store).join("lock"))?;
        let meta = lock.metadata()?;
        ensure!(
            meta.is_file()
                && meta.nlink() == 1
                && meta.uid() == home.metadata()?.uid()
                && meta.mode() & 0o077 == 0
        );
        lock.try_lock()?;
        let tx = Self {
            home,
            directory,
            provider,
            store,
            lock,
            revision,
        };
        let mut saved = tx.check()?;
        ensure!(
            saved.is_object()
                && saved
                    .get("wslProvider")
                    .is_none_or(|v| v == &json!(provider))
        );
        saved["wslProvider"] = json!(provider);
        Ok((tx, saved))
    }

    pub fn check(&self) -> Result<Value> {
        ensure!(same_directory(
            &self.home.metadata()?,
            &open_directory(self.directory)?.metadata()?
        ));
        ensure!(same_directory(
            &self.store.metadata()?,
            &open_store(self.home)?.context("store moved")?.metadata()?
        ));
        ensure!(same_directory(
            &self.lock.metadata()?,
            &pinned(&self.store).join("lock").symlink_metadata()?
        ));
        let (saved, revision) = snapshot(self.home, self.provider)?;
        ensure!(self.revision == revision, "WSL account store changed");
        Ok(saved)
    }

    pub fn native(&self) -> Result<NativeFiles> {
        NativeFiles::read(
            &pinned(self.home),
            self.home.metadata()?.uid(),
            self.provider,
        )
    }

    pub fn commit(&mut self, saved: &Value) -> Result<()> {
        let data = Zeroizing::new(serde_json::to_vec_pretty(saved)?);
        ensure!(data.len() as u64 <= LIMIT);
        let staged = stage(&self.store, &data)?;
        self.check()?;
        staged.persist(pinned(&self.store).join("store.json"))?;
        self.store.sync_all()?;
        let (observed, revision) = snapshot(self.home, self.provider)?;
        ensure!(observed == *saved, "account write could not be confirmed");
        self.revision = revision;
        Ok(())
    }

    pub fn write_file(
        &self,
        name: &'static str,
        before: &NativeFiles,
        after: &NativeFiles,
    ) -> Result<()> {
        let staged = after
            .get(name)
            .map(|bytes| stage(self.home, bytes))
            .transpose()?;
        self.check()?;
        ensure!(self.native()? == *before, "native configuration changed");
        let path = pinned(self.home).join(name);
        match staged {
            Some(file) => {
                if before.get(name).is_none() {
                    file.persist_noclobber(path)?;
                } else {
                    file.persist(path)?;
                }
            }
            None => fs::remove_file(path)?,
        }
        self.home.sync_all()?;
        Ok(())
    }
}

fn stage(directory: &File, bytes: &[u8]) -> Result<tempfile::NamedTempFile> {
    let mut staged = tempfile::NamedTempFile::new_in(pinned(directory))?;
    staged.write_all(bytes)?;
    staged.as_file().sync_all()?;
    Ok(staged)
}
