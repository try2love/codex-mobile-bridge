//! Client for an already OS-admitted Hosted provider connection. It owns no
//! native process, and closing it can only close this private stream.
use super::{
    Frames, HostedIdentity, MAX_CONTROL_REQUESTS,
    control::{ClientFrame, PROTOCOL, ServerFrame, send},
    router::{ServerRequest, ServerRequests, approval_target, retire_requests},
};
use crate::app_server::{AppServerError, Incoming, RequestCancellation};
use serde_json::Value;
use std::{
    collections::HashMap,
    io,
    sync::{
        Arc, Mutex as StdMutex, OnceLock,
        atomic::{AtomicBool, AtomicU64, Ordering},
    },
    time::Duration,
};
use tokio::{
    io::{AsyncRead, AsyncWrite, AsyncWriteExt},
    sync::{Mutex, broadcast, oneshot, watch},
    time::{Instant, timeout, timeout_at},
};

type Observer = Box<dyn Fn(&Value) + Send + Sync>;
type Reply = oneshot::Sender<Result<Value, AppServerError>>;
struct Connection {
    generation: u64,
    identity: HostedIdentity,
    next_id: AtomicU64,
    writer: Mutex<Box<dyn AsyncWrite + Unpin + Send>>,
    pending: StdMutex<HashMap<u64, Reply>>,
    approvals: StdMutex<ServerRequests>,
    observer: OnceLock<Observer>,
    events: broadcast::Sender<Incoming>,
    first_subscription: StdMutex<Option<broadcast::Receiver<Incoming>>>,
    closed: AtomicBool,
    shutdown: watch::Sender<bool>,
}
pub struct HostedClient {
    connection: Arc<Connection>,
}

impl Connection {
    fn close(&self) {
        if self.closed.swap(true, Ordering::AcqRel) {
            return;
        }
        self.shutdown.send_replace(true);
        for (_, reply) in self
            .pending
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .drain()
        {
            let _ = reply.send(Err(unknown()));
        }
        self.approvals
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .clear();
        let _ = self.events.send(Incoming::Disconnected {
            generation: self.generation,
            reason: "Hosted Desktop 控制连接已关闭".into(),
        });
    }
    fn observe(&self, value: &Value) -> io::Result<()> {
        if value.get("method").is_none() {
            return Err(super::control::invalid());
        }
        let mut approvals = self.approvals.lock().unwrap_or_else(|e| e.into_inner());
        if value.get("id").is_none() {
            retire_requests(&mut approvals, value, None);
        } else if approval_target(value).is_some() {
            let key = super::router::id_key(&value["id"]).ok_or_else(super::control::invalid)?;
            if let Some(existing) = approvals.get(&key) {
                return if existing.value == *value {
                    Ok(())
                } else {
                    Err(super::control::invalid())
                };
            }
            if approvals.len() >= MAX_CONTROL_REQUESTS {
                return Err(super::control::invalid());
            }
            approvals.insert(key, ServerRequest::new(value.clone(), None));
        }
        drop(approvals);
        if let Some(observer) = self.observer.get() {
            observer(value);
        }
        let _ = self.events.send(Incoming::Message {
            generation: self.generation,
            value: value.clone(),
        });
        Ok(())
    }
}
impl HostedClient {
    pub(crate) async fn connect_admitted<S>(
        stream: S,
        expected: HostedIdentity,
        token: &str,
        connect_timeout: Duration,
    ) -> Result<Self, AppServerError>
    where
        S: AsyncRead + AsyncWrite + Unpin + Send + 'static,
    {
        if crate::app_server::current_server_version(&expected.server_info)
            != Some(expected.version.as_str())
            || expected.generation.is_nil()
            || expected.native_pid == 0
            || !expected.home.is_absolute()
        {
            return Err(AppServerError::Unsupported(
                "Hosted Desktop 当前原生身份无效".into(),
            ));
        }
        let (reader, mut writer) = tokio::io::split(stream);
        let mut reader = Frames::with_limit(reader, 65536);
        let pending = timeout(connect_timeout, async {
            send(
                &mut writer,
                &ClientFrame::Hello {
                    protocol: PROTOCOL.into(),
                    generation: expected.generation,
                    token: token.to_owned(),
                },
            )
            .await?;
            let value = reader.next().await?.ok_or_else(super::control::invalid)?;
            match serde_json::from_value(value).map_err(|_| super::control::invalid())? {
                ServerFrame::Hello {
                    protocol,
                    identity,
                    pending,
                } if protocol == PROTOCOL
                    && identity == expected
                    && pending.len() <= MAX_CONTROL_REQUESTS =>
                {
                    Ok(pending)
                }
                _ => Err(super::control::invalid()),
            }
        })
        .await
        .map_err(|_| AppServerError::Handshake("Hosted Desktop 连接超时".into()))?
        .map_err(|_| AppServerError::Handshake("Hosted Desktop 控制身份或协议无法核验".into()))?;
        reader.limit = super::MAX_FRAME;
        let generation = crate::app_server::NEXT_GENERATION.fetch_add(1, Ordering::Relaxed);
        if generation == 0 || generation == u64::MAX {
            return Err(AppServerError::NotSent("连接代次已耗尽".into()));
        }
        let (events, initial) = broadcast::channel(128);
        let connection = Arc::new(Connection {
            generation,
            identity: expected,
            next_id: AtomicU64::new(1),
            writer: Mutex::new(Box::new(writer)),
            pending: StdMutex::new(HashMap::new()),
            approvals: StdMutex::new(HashMap::new()),
            observer: OnceLock::new(),
            events,
            first_subscription: StdMutex::new(Some(initial)),
            closed: AtomicBool::new(false),
            shutdown: watch::channel(false).0,
        });
        let task_connection = connection.clone();
        for value in pending {
            connection
                .observe(&value)
                .map_err(|_| AppServerError::Handshake("原生审批快照无法核验".into()))?;
        }
        tokio::spawn(async move {
            let mut stopped = task_connection.shutdown.subscribe();
            loop {
                if *stopped.borrow() {
                    break;
                }
                let value = tokio::select! {
                    biased;
                    _ = stopped.changed() => break,
                    value = reader.next() => match value { Ok(Some(value)) => value, _ => break },
                };
                match serde_json::from_value(value) {
                    Ok(ServerFrame::Reply { id, result }) => {
                        if let Some(reply) = task_connection
                            .pending
                            .lock()
                            .unwrap_or_else(|e| e.into_inner())
                            .remove(&id)
                        {
                            let _ = reply.send(result);
                        }
                    }
                    Ok(ServerFrame::Event { generation, value })
                        if generation == task_connection.identity.generation =>
                    {
                        if task_connection.observe(&value).is_err() {
                            break;
                        }
                    }
                    _ => break,
                }
            }
            task_connection.close();
            let _ = timeout(Duration::from_secs(1), async {
                task_connection.writer.lock().await.shutdown().await
            })
            .await;
        });
        Ok(Self { connection })
    }
    pub fn identity(&self) -> &HostedIdentity {
        &self.connection.identity
    }
    pub fn generation(&self) -> u64 {
        self.connection.generation
    }
    pub fn server_info(&self) -> &Value {
        &self.connection.identity.server_info
    }
    pub fn is_connected(&self) -> bool {
        !self.connection.closed.load(Ordering::Acquire)
    }
    pub fn subscribe(&self) -> broadcast::Receiver<Incoming> {
        self.connection
            .first_subscription
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .take()
            .unwrap_or_else(|| self.connection.events.subscribe())
    }
    pub(crate) fn observe_notifications(&self, observer: Observer) {
        let _ = self.connection.observer.set(observer);
    }
    fn check(&self, generation: u64) -> Result<(), AppServerError> {
        if generation != self.generation() {
            return Err(AppServerError::StaleGeneration {
                expected: generation,
                actual: self.generation(),
            });
        }
        if !self.is_connected() {
            return Err(AppServerError::NotSent(
                "Hosted Desktop 控制连接已关闭".into(),
            ));
        }
        Ok(())
    }
    pub async fn request(
        &self,
        generation: u64,
        method: &str,
        params: Value,
        request_timeout: Duration,
        cancellation: Option<&RequestCancellation>,
    ) -> Result<Value, AppServerError> {
        self.check(generation)?;
        let id = self.identifier()?;
        self.dispatch(
            id,
            ClientFrame::Request {
                id,
                generation: self.identity().generation,
                method: method.into(),
                params,
                execution: super::router::WRITE_METHODS.contains(&method),
            },
            request_timeout,
            cancellation,
        )
        .await
    }
    pub async fn respond_to_server_request(
        &self,
        generation: u64,
        request_id: &Value,
        result: Value,
    ) -> Result<(), AppServerError> {
        self.check(generation)?;
        let key = super::router::id_key(request_id)
            .ok_or_else(|| AppServerError::NotSent("原生审批编号无效".into()))?;
        let request = self
            .connection
            .approvals
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .remove(&key)
            .ok_or_else(|| AppServerError::NotSent("原生审批已处理或不属于当前控制连接".into()))?;
        let (thread, turn) = request
            .target()
            .ok_or_else(|| AppServerError::NotSent("原生审批归属无效".into()))?;
        let id = self.identifier()?;
        self.dispatch(
            id,
            ClientFrame::Respond {
                id,
                generation: self.identity().generation,
                request_id: request_id.clone(),
                thread,
                turn: turn.to_owned(),
                result,
            },
            Duration::from_secs(30),
            None,
        )
        .await
        .map(|_| ())
    }
    fn identifier(&self) -> Result<u64, AppServerError> {
        let id = self.connection.next_id.fetch_add(1, Ordering::Relaxed);
        if id == 0 || id >= 4096 {
            self.connection.close();
            return Err(AppServerError::NotSent(
                "Hosted Desktop 控制连接需要重新核验".into(),
            ));
        }
        Ok(id)
    }
    async fn dispatch(
        &self,
        id: u64,
        frame: ClientFrame,
        request_timeout: Duration,
        cancellation: Option<&RequestCancellation>,
    ) -> Result<Value, AppServerError> {
        let value = serde_json::to_value(frame)
            .map_err(|_| AppServerError::NotSent("控制请求格式无效".into()))?;
        if serde_json::to_vec(&value)
            .map_err(|_| AppServerError::NotSent("控制请求格式无效".into()))?
            .len()
            > 16 * 1024 * 1024
        {
            return Err(AppServerError::NotSent("控制请求超过大小限制".into()));
        }
        let deadline = Instant::now() + request_timeout;
        let mut stopped = self.connection.shutdown.subscribe();
        let cancelled = async {
            if let Some(token) = cancellation {
                token.cancelled().await
            } else {
                std::future::pending::<()>().await
            }
        };
        tokio::pin!(cancelled);
        let mut writer = tokio::select! {
            biased;
            _ = &mut cancelled => return Err(AppServerError::NotSent("控制请求在发送前取消".into())),
            _ = stopped.changed() => return Err(AppServerError::NotSent("控制连接已关闭".into())),
            writer = timeout_at(deadline, self.connection.writer.lock()) => writer.map_err(|_| AppServerError::NotSent("控制请求排队超时".into()))?,
        };
        self.check(self.generation())?;
        if Instant::now() >= deadline {
            return Err(AppServerError::NotSent("控制请求在发送前超时".into()));
        }
        let (reply, response) = oneshot::channel();
        {
            let mut pending = self
                .connection
                .pending
                .lock()
                .unwrap_or_else(|e| e.into_inner());
            if pending.len() >= MAX_CONTROL_REQUESTS {
                return Err(AppServerError::NotSent("控制请求已满".into()));
            }
            pending.insert(id, reply);
        }
        let _pending = Pending {
            connection: self.connection.clone(),
            id,
        };
        let sent = tokio::select! {
            biased;
            result = super::write_frame(&mut *writer, &value) => result.is_ok(),
            _ = &mut cancelled => false,
            _ = stopped.changed() => false,
            _ = tokio::time::sleep_until(deadline) => false,
        };
        drop(writer);
        if !sent {
            self.connection.close();
            return Err(unknown());
        }
        // EOF may follow a complete reply before this task is polled again.
        tokio::select! {
            biased;
            result = timeout_at(deadline, response) => result.map_err(|_| unknown())?.map_err(|_| unknown())?,
            _ = &mut cancelled => Err(unknown()),
            _ = stopped.changed() => Err(unknown()),
        }
    }
    pub async fn close(&self) {
        self.connection.close();
        use tokio::io::AsyncWriteExt;
        let _ = timeout(Duration::from_secs(1), async {
            self.connection.writer.lock().await.shutdown().await
        })
        .await;
    }
}
impl Drop for HostedClient {
    fn drop(&mut self) {
        self.connection.close();
    }
}
struct Pending {
    connection: Arc<Connection>,
    id: u64,
}
impl Drop for Pending {
    fn drop(&mut self) {
        self.connection
            .pending
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .remove(&self.id);
    }
}
fn unknown() -> AppServerError {
    AppServerError::UnknownResult("原生操作结果尚未确认，不会重复提交".into())
}
