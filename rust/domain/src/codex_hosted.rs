use crate::{
    CanonicalPath, DaemonProcessIdentity, IdentityValidationError, PathFlavor,
    RuntimeOwnerIdentity, RuntimeSocketIdentity,
};
use serde::{Deserialize, Serialize};
use uuid::Uuid;
#[cfg(test)]
mod tests;

/// The Native representation remains the current Rust receipt shape. Hosted
/// adds a distinct proof; it never substitutes an adapter PID for a native peer.
#[derive(Clone, Debug, Deserialize, Eq, PartialEq, Serialize)]
#[serde(untagged, deny_unknown_fields)]
pub enum RuntimeEndpointIdentity {
    Native(RuntimeSocketIdentity),
    Hosted { hosted: Box<HostedRuntimeIdentity> },
}
impl From<RuntimeSocketIdentity> for RuntimeEndpointIdentity {
    fn from(value: RuntimeSocketIdentity) -> Self {
        Self::Native(value)
    }
}
impl RuntimeEndpointIdentity {
    pub fn native(&self) -> Option<&RuntimeSocketIdentity> {
        match self {
            Self::Native(socket) => Some(socket),
            _ => None,
        }
    }
    pub fn native_mut(&mut self) -> Option<&mut RuntimeSocketIdentity> {
        match self {
            Self::Native(socket) => Some(socket),
            _ => None,
        }
    }
    pub fn hosted(&self) -> Option<&HostedRuntimeIdentity> {
        match self {
            Self::Hosted { hosted } => Some(hosted),
            _ => None,
        }
    }
}
#[derive(Clone, Debug, Deserialize, Eq, PartialEq, Serialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct HostedProcessIdentity {
    pub process: DaemonProcessIdentity,
    pub parent_pid: u32,
}
#[derive(Clone, Debug, Deserialize, Eq, PartialEq, Serialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct HostedRuntimeIdentity {
    pub generation: Uuid,
    pub record_path: CanonicalPath,
    pub pipe_name: String,
    pub home_object_id: String,
    pub app: HostedProcessIdentity,
    pub host: Option<HostedProcessIdentity>,
    pub adapter: HostedProcessIdentity,
    pub native_parent_pid: u32,
}
impl HostedRuntimeIdentity {
    pub(crate) fn validate(
        &self,
        runtime: &RuntimeOwnerIdentity,
    ) -> Result<(), IdentityValidationError> {
        let invalid =
            IdentityValidationError("invalid Hosted runtime process or endpoint identity");
        let home = &runtime.codex_home;
        self.record_path.validate()?;
        if home.flavor() != PathFlavor::Windows
            || runtime.daemon.image.flavor() != PathFlavor::Windows
            || self.generation.is_nil()
            || self.home_object_id.trim().is_empty()
            || self.home_object_id.chars().any(char::is_control)
            || !self.record_path.is_descendant_of(home)
            || self.record_path.as_str()
                != format!(
                    "{}\\bridge-rust-hosted\\active.json",
                    home.as_str().trim_end_matches('\\')
                )
        {
            return Err(invalid);
        }
        let prefix = r"\\.\pipe\cmb-codex-hosted-";
        let pipe = self
            .pipe_name
            .strip_prefix(prefix)
            .and_then(|s| Uuid::parse_str(s).ok())
            .filter(|id| !id.is_nil());
        if pipe.is_none_or(|id| self.pipe_name != format!("{prefix}{id}")) {
            return Err(invalid);
        }
        let parent = self.host.as_ref().unwrap_or(&self.app);
        if self.native_parent_pid != self.adapter.process.pid
            || self.adapter.parent_pid != parent.process.pid
            || self.host.as_ref().is_some_and(|host| {
                host.parent_pid != self.app.process.pid
                    || host.process.image != self.app.process.image
            })
        {
            return Err(invalid);
        }
        let mut pids = vec![runtime.daemon.pid];
        for process in [&self.app, &self.adapter]
            .into_iter()
            .chain(self.host.iter())
        {
            process.process.validate()?;
            if process.process.image.flavor() != PathFlavor::Windows
                || process.process.user_identity != runtime.daemon.user_identity
                || process.parent_pid == 0
                || pids.contains(&process.process.pid)
            {
                return Err(invalid);
            }
            pids.push(process.process.pid);
        }
        let created = |process: &DaemonProcessIdentity| {
            process
                .creation_token
                .parse::<u64>()
                .ok()
                .filter(|value| *value > 0 && value.to_string() == process.creation_token)
                .ok_or(invalid)
        };
        for (parent, child) in [
            (&self.app.process, &parent.process),
            (&parent.process, &self.adapter.process),
            (&self.adapter.process, &runtime.daemon),
        ] {
            if created(parent)? > created(child)? {
                return Err(invalid);
            }
        }
        Ok(())
    }
}
