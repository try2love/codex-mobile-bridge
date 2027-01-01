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
fn helper_image_belongs_to_app(app: &CanonicalPath, helper: &CanonicalPath) -> bool {
    if app == helper {
        return true;
    }
    if app.flavor() != PathFlavor::Posix || helper.flavor() != PathFlavor::Posix {
        return false;
    }
    let Some((bundle, executable)) = app.as_str().rsplit_once("/Contents/MacOS/") else {
        return false;
    };
    bundle.ends_with(".app")
        && !executable.is_empty()
        && !executable.contains('/')
        && helper
            .as_str()
            .strip_prefix(&format!("{bundle}/Contents/Frameworks/"))
            .and_then(|relative| relative.rsplit_once(".app/Contents/MacOS/"))
            .is_some_and(|(bundle, image)| {
                !bundle.is_empty() && !image.is_empty() && !image.contains('/')
            })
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
        let record = match home.flavor() {
            PathFlavor::Windows => format!(
                "{}\\bridge-rust-hosted\\active.json",
                home.as_str().trim_end_matches('\\')
            ),
            PathFlavor::Posix => format!(
                "{}/bridge-rust-hosted/active.json",
                home.as_str().trim_end_matches('/')
            ),
        };
        if runtime.daemon.image.flavor() != home.flavor()
            || self.generation.is_nil()
            || self.home_object_id.trim().is_empty()
            || self.home_object_id.chars().any(char::is_control)
            || !self.record_path.is_descendant_of(home)
            || self.record_path.as_str() != record
        {
            return Err(invalid);
        }
        let prefix = match home.flavor() {
            PathFlavor::Windows => r"\\.\pipe\cmb-codex-hosted-".to_owned(),
            PathFlavor::Posix => format!(
                "{}/bridge-rust-hosted/control-",
                home.as_str().trim_end_matches('/')
            ),
        };
        let suffix = if home.flavor() == PathFlavor::Posix {
            ".sock"
        } else {
            ""
        };
        let pipe = self
            .pipe_name
            .strip_prefix(&prefix)
            .and_then(|s| s.strip_suffix(suffix))
            .and_then(|s| Uuid::parse_str(s).ok())
            .filter(|id| !id.is_nil());
        if pipe.is_none_or(|id| self.pipe_name != format!("{prefix}{id}{suffix}"))
            || (home.flavor() == PathFlavor::Posix && self.pipe_name.len() >= 100)
        {
            return Err(invalid);
        }
        let parent = self.host.as_ref().unwrap_or(&self.app);
        if self.native_parent_pid != self.adapter.process.pid
            || self.adapter.parent_pid != parent.process.pid
            || self.host.as_ref().is_some_and(|host| {
                host.parent_pid != self.app.process.pid
                    || !helper_image_belongs_to_app(&self.app.process.image, &host.process.image)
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
            if process.process.image.flavor() != home.flavor()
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
