//! The native socket and App-owned stdio transports share the current Codex
//! operations. Only the socket backend owns a short-lived native proxy child.
use super::{AppServerError, Incoming, NativeClient, NotificationObserver, RequestCancellation};
use crate::hosted::HostedIdentity;
#[cfg(any(windows, unix, test))]
use crate::hosted::client::HostedClient;
use serde_json::Value;
use std::{ffi::OsStr, path::Path, time::Duration};
use tokio::sync::broadcast;

enum Backend {
    Native(NativeClient),
    #[cfg(any(windows, unix, test))]
    Hosted(HostedClient),
}
pub struct AppServerClient {
    backend: Backend,
}

impl AppServerClient {
    pub async fn connect(
        cli: impl AsRef<OsStr>,
        socket_path: &Path,
        codex_home: &Path,
        client_name: &str,
        connect_timeout: Duration,
    ) -> Result<Self, AppServerError> {
        NativeClient::connect(cli, socket_path, codex_home, client_name, connect_timeout)
            .await
            .map(Self::from_native)
    }
    pub(super) fn from_native(client: NativeClient) -> Self {
        Self {
            backend: Backend::Native(client),
        }
    }
    #[cfg(any(windows, unix, test))]
    pub(crate) fn from_hosted(client: HostedClient) -> Self {
        Self {
            backend: Backend::Hosted(client),
        }
    }
    pub fn hosted_identity(&self) -> Option<&HostedIdentity> {
        #[cfg(any(windows, unix, test))]
        if let Backend::Hosted(client) = &self.backend {
            return Some(client.identity());
        }
        None
    }
    pub fn generation(&self) -> u64 {
        match &self.backend {
            Backend::Native(client) => client.generation(),
            #[cfg(any(windows, unix, test))]
            Backend::Hosted(client) => client.generation(),
        }
    }
    pub fn server_info(&self) -> &Value {
        match &self.backend {
            Backend::Native(client) => client.server_info(),
            #[cfg(any(windows, unix, test))]
            Backend::Hosted(client) => client.server_info(),
        }
    }
    pub fn is_connected(&self) -> bool {
        match &self.backend {
            Backend::Native(client) => client.is_connected(),
            #[cfg(any(windows, unix, test))]
            Backend::Hosted(client) => client.is_connected(),
        }
    }
    pub fn subscribe(&self) -> broadcast::Receiver<Incoming> {
        match &self.backend {
            Backend::Native(client) => client.subscribe(),
            #[cfg(any(windows, unix, test))]
            Backend::Hosted(client) => client.subscribe(),
        }
    }
    pub(crate) fn observe_notifications(&self, observer: NotificationObserver) {
        match &self.backend {
            Backend::Native(client) => client.observe_notifications(observer),
            #[cfg(any(windows, unix, test))]
            Backend::Hosted(client) => client.observe_notifications(observer),
        }
    }
    #[cfg(windows)]
    pub(crate) async fn proxy_pid(&self) -> Option<u32> {
        match &self.backend {
            Backend::Native(client) => client.proxy_pid().await,
            Backend::Hosted(_) => None,
        }
    }
    pub async fn request(
        &self,
        generation: u64,
        method: &str,
        params: Value,
        request_timeout: Duration,
        cancellation: Option<&RequestCancellation>,
    ) -> Result<Value, AppServerError> {
        match &self.backend {
            Backend::Native(client) => {
                client
                    .request(generation, method, params, request_timeout, cancellation)
                    .await
            }
            #[cfg(any(windows, unix, test))]
            Backend::Hosted(client) => {
                client
                    .request(generation, method, params, request_timeout, cancellation)
                    .await
            }
        }
    }
    pub async fn respond_to_server_request(
        &self,
        generation: u64,
        request_id: &Value,
        result: Value,
    ) -> Result<(), AppServerError> {
        match &self.backend {
            Backend::Native(client) => {
                client
                    .respond_to_server_request(generation, request_id, result)
                    .await
            }
            #[cfg(any(windows, unix, test))]
            Backend::Hosted(client) => {
                client
                    .respond_to_server_request(generation, request_id, result)
                    .await
            }
        }
    }
    pub async fn close(&self) {
        match &self.backend {
            Backend::Native(client) => client.close().await,
            #[cfg(any(windows, unix, test))]
            Backend::Hosted(client) => client.close().await,
        }
    }
}
