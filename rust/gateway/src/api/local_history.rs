//! Every read is bound to both the registered directories and the current
//! enablement. Re-enabling the same directories retires any in-flight work.
use super::Gateway;
mod images;
use anyhow::{Result, ensure};
pub(crate) use images::Images;
pub(super) use images::{ImageQuery, image_response};
use std::{
    path::{Path, PathBuf},
    sync::{Arc, RwLock},
    time::Duration,
};
use uuid::Uuid;

pub(crate) trait LocalStore: Send + Sync + Sized + 'static {
    type Error: Send + 'static;
    const READ_TIMEOUT: Duration = Duration::from_secs(5);
    fn home(user_home: &Path) -> PathBuf;
    fn open(home: &Path, identity: &str) -> Result<Self>;
    fn configured(home: &Path) -> bool;
    fn identity(home: &Path) -> Result<String>;
    fn validate(&self) -> Result<()>;
    fn save(profile: &mut bridge_storage::Profile, identity: Option<String>);
    fn denied() -> Self::Error;
    fn unavailable() -> Self::Error;
}

pub(crate) struct History<S> {
    store: std::marker::PhantomData<S>,
    home: PathBuf,
    registration: RwLock<Option<Registration>>,
    slots: Arc<tokio::sync::Semaphore>,
}

#[derive(Clone)]
pub(crate) struct Registration {
    pub identity: String,
    pub generation: Uuid,
}

impl<S: LocalStore> History<S> {
    pub fn new(user_home: &Path, identity: Option<String>) -> Self {
        // GetTempPath and user profiles can use 8.3 names. Resolve only the
        // system-supplied root. Stores must still verify their own members.
        #[cfg(windows)]
        let resolved = bridge_platform::inspect_local_directory(user_home).ok();
        #[cfg(windows)]
        let user_home = resolved
            .as_ref()
            .map_or(user_home, |dir| Path::new(&dir.canonical_path));
        Self {
            home: S::home(user_home),
            store: std::marker::PhantomData,
            registration: RwLock::new(identity.map(|identity| Registration {
                identity,
                generation: Uuid::new_v4(),
            })),
            slots: Arc::new(tokio::sync::Semaphore::new(4)),
        }
    }

    pub fn configured(&self) -> bool {
        self.home.is_absolute() && S::configured(&self.home)
    }

    pub fn current(&self) -> Option<Registration> {
        self.registration.read().unwrap().clone()
    }

    pub fn active(&self, generation: Uuid) -> bool {
        self.registration
            .read()
            .unwrap()
            .as_ref()
            .is_some_and(|entry| entry.generation == generation)
    }

    pub async fn read<T: Send + 'static>(
        self: &Arc<Self>,
        generation: Uuid,
        project: impl FnOnce(S) -> Result<T, S::Error> + Send + 'static,
    ) -> Result<T, S::Error> {
        let slot = self
            .slots
            .clone()
            .try_acquire_owned()
            .map_err(|_| S::unavailable())?;
        self.checked_read(generation, slot, project).await
    }

    // A foreground action or the single subscription poll may wait behind
    // prefetch reads. Keep the same four-worker limit through cancellation.
    pub(super) async fn read_waiting<T: Send + 'static>(
        self: &Arc<Self>,
        generation: Uuid,
        project: impl FnOnce(S) -> Result<T, S::Error> + Send + 'static,
    ) -> Result<T, S::Error> {
        let slot = tokio::time::timeout(Duration::from_secs(3), self.slots.clone().acquire_owned())
            .await
            .map_err(|_| S::unavailable())?
            .map_err(|_| S::unavailable())?;
        self.checked_read(generation, slot, project).await
    }

    async fn checked_read<T: Send + 'static>(
        self: &Arc<Self>,
        generation: Uuid,
        slot: tokio::sync::OwnedSemaphorePermit,
        project: impl FnOnce(S) -> Result<T, S::Error> + Send + 'static,
    ) -> Result<T, S::Error> {
        let entry = self
            .current()
            .filter(|entry| entry.generation == generation)
            .ok_or_else(S::denied)?;
        let history = self.clone();
        let job = tokio::task::spawn_blocking(move || {
            let _slot = slot;
            let check = || {
                if history.active(generation)
                    && S::identity(&history.home).ok().as_ref() == Some(&entry.identity)
                {
                    Ok(())
                } else {
                    Err(S::denied())
                }
            };
            check()?;
            let store = S::open(&history.home, &entry.identity).map_err(|_| S::denied())?;
            let value = project(store)?;
            check()?;
            Ok(value)
        });
        tokio::time::timeout(S::READ_TIMEOUT, job)
            .await
            .map_err(|_| S::unavailable())?
            .map_err(|_| S::unavailable())?
    }

    pub(crate) async fn set_enabled(
        self: &Arc<Self>,
        service: &Gateway,
        enabled: bool,
    ) -> Result<()> {
        ensure!(service.local_management, "仅可由本机管理历史");
        let _guard = service.profile_write_lock.lock().await;
        if self.current().is_some() == enabled {
            return Ok(());
        }
        let next = if enabled {
            let history = self.clone();
            Some(
                tokio::task::spawn_blocking(move || {
                    let identity = S::identity(&history.home)?;
                    S::open(&history.home, &identity)?.validate()?;
                    ensure!(S::identity(&history.home)? == identity, "客户端目录已变化");
                    Ok::<_, anyhow::Error>(Registration {
                        identity,
                        generation: Uuid::new_v4(),
                    })
                })
                .await??,
            )
        } else {
            None
        };
        let mut profile = service.directory.read()?;
        S::save(
            &mut profile,
            next.as_ref().map(|entry| entry.identity.clone()),
        );
        service.directory.save_runtime_profile(&profile)?;
        *self.registration.write().unwrap() = next;
        service.updates.clients_changed();
        Ok(())
    }
}

pub(super) fn access() -> serde_json::Value {
    serde_json::json!({"gateway":"rust","source":"desktop","runtime":null,"readOnly":true,
        "canSend":false,"canInterrupt":false,"canApprove":false,"canReconnect":false,
        "canConfigure":false,"canEditMessages":false})
}
