use crate::api::Shared;
use axum::{
    Json,
    body::Body,
    extract::{Path, Query, State},
    http::{HeaderMap, StatusCode, header},
    response::{IntoResponse, Response},
};
use bridge_providers::updates::{Catalog, Package, Platform, RELEASES_API, Version};
use bridge_storage::device_info::{DeviceInfo, DeviceKind};
use futures_util::StreamExt;
use reqwest::header::{ACCEPT, ACCEPT_ENCODING, CONTENT_ENCODING, CONTENT_LENGTH, LOCATION};
use serde::Deserialize;
use serde_json::{Value, json};
use sha2::{Digest, Sha256};
use std::{
    collections::HashMap,
    path::{Path as FsPath, PathBuf},
    sync::{
        Arc,
        atomic::{AtomicU64, AtomicUsize, Ordering},
    },
    time::{Duration, SystemTime},
};
use tokio::{
    fs,
    io::{AsyncReadExt, AsyncSeekExt, AsyncWriteExt, SeekFrom},
    sync::{Mutex, Notify},
    time::{Instant, timeout, timeout_at},
};
use tokio_util::io::ReaderStream;

const CACHE_SECONDS: u64 = 24 * 60 * 60;
const CATALOG_SECONDS: Duration = Duration::from_secs(5 * 60);
const DOWNLOAD_SECONDS: Duration = Duration::from_secs(10 * 60);
const MAX_JOBS: usize = 2;
const MAX_REDIRECTS: usize = 5;

#[derive(Clone)]
pub struct MobileUpdates {
    directory: PathBuf,
    client: reqwest::Client,
    catalog: Arc<Mutex<CatalogCache>>,
    jobs: Arc<Mutex<HashMap<String, Arc<Job>>>>,
    shutdown: tokio_util::sync::CancellationToken,
}

struct CatalogCache {
    value: Option<Arc<Catalog>>,
    fetched_at: Option<Instant>,
    checked_at: u64,
}

struct Job {
    id: String,
    package: Package,
    state: Mutex<JobState>,
    used: Mutex<SystemTime>,
    readers: AtomicUsize,
    downloaded: AtomicU64,
    changed: Notify,
}

struct JobState {
    state: &'static str,
    error: String,
}

struct ReaderLease(Arc<Job>);

impl Drop for ReaderLease {
    fn drop(&mut self) {
        self.0.readers.fetch_sub(1, Ordering::AcqRel);
    }
}

#[derive(Deserialize, Default)]
#[serde(default, deny_unknown_fields)]
pub(crate) struct CheckQuery {
    current: String,
}

impl MobileUpdates {
    pub fn new(directory: &FsPath, shutdown: tokio_util::sync::CancellationToken) -> Arc<Self> {
        let client = reqwest::Client::builder()
            .redirect(reqwest::redirect::Policy::none())
            .user_agent("Codex-Mobile-Bridge")
            .build()
            .expect("mobile update HTTP client configuration is static");
        Arc::new(Self {
            directory: directory.join("mobile-updates"),
            client,
            catalog: Arc::new(Mutex::new(CatalogCache {
                value: None,
                fetched_at: None,
                checked_at: 0,
            })),
            jobs: Arc::new(Mutex::new(HashMap::new())),
            shutdown,
        })
    }

    fn ensure_open(&self) -> Result<(), String> {
        if self.shutdown.is_cancelled() {
            Err("网关正在关闭".into())
        } else {
            Ok(())
        }
    }

    async fn catalog(&self) -> Result<Arc<Catalog>, String> {
        self.ensure_open()?;
        let mut cache = self.catalog.lock().await;
        if let (Some(value), Some(fetched_at)) = (&cache.value, cache.fetched_at)
            && fetched_at.elapsed() < CATALOG_SECONDS
        {
            return Ok(value.clone());
        }
        let response = timeout(
            Duration::from_secs(15),
            self.client
                .get(RELEASES_API)
                .header(ACCEPT, "application/vnd.github+json")
                .header(ACCEPT_ENCODING, "identity")
                .send(),
        )
        .await
        .map_err(|_| "电脑无法获取 GitHub 版本信息，请检查电脑网络后重试".to_owned())?
        .map_err(|_| "电脑无法获取 GitHub 版本信息，请检查电脑网络后重试".to_owned())?;
        if response.status().is_redirection() || !response.status().is_success() {
            return Err("电脑无法获取 GitHub 版本信息，请检查电脑网络后重试".into());
        }
        let mut body = Vec::new();
        let mut stream = response.bytes_stream();
        let deadline = Instant::now() + Duration::from_secs(15);
        loop {
            let chunk = match timeout_at(deadline, stream.next()).await {
                Ok(Some(chunk)) => chunk,
                Ok(None) => break,
                Err(_) => {
                    return Err("电脑无法获取 GitHub 版本信息，请检查电脑网络后重试".into());
                }
            };
            let chunk = chunk
                .map_err(|_| "电脑无法获取 GitHub 版本信息，请检查电脑网络后重试".to_owned())?;
            if body.len().saturating_add(chunk.len()) > bridge_providers::updates::MAX_METADATA {
                return Err("GitHub 版本信息过大".into());
            }
            body.extend_from_slice(&chunk);
        }
        let catalog = Arc::new(
            Catalog::parse(&body)
                .map_err(|_| "电脑无法获取 GitHub 版本信息，请检查电脑网络后重试".to_owned())?,
        );
        cache.value = Some(catalog.clone());
        cache.fetched_at = Some(Instant::now());
        cache.checked_at = SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap_or_default()
            .as_secs();
        Ok(catalog)
    }

    pub async fn announcement_snapshot(
        &self,
        device: Option<&DeviceInfo>,
    ) -> Result<Value, String> {
        let Some(platform) = device
            .filter(|device| device.kind == DeviceKind::App)
            .and_then(|device| {
                device
                    .platform
                    .as_deref()
                    .and_then(|platform| match platform {
                        "Android" => Some(Platform::Android),
                        "iOS" => Some(Platform::Ios),
                        "HarmonyOS" => Some(Platform::Harmony),
                        _ => None,
                    })
            })
        else {
            return Ok(json!({"schema":1,"checkedAt":0,"releases":[]}));
        };
        let Some(device) = device else {
            return Ok(json!({"schema":1,"checkedAt":0,"releases":[]}));
        };
        let current = device
            .app_version
            .as_deref()
            .and_then(|value| Version::parse(value).ok());
        let Some(current) = current else {
            return Ok(json!({"schema":1,"checkedAt":0,"releases":[]}));
        };
        let catalog = self.catalog().await?;
        let releases = catalog
            .announcements(platform, &current)
            .into_iter()
            .map(serde_json::to_value)
            .collect::<Result<Vec<_>, _>>()
            .map_err(|_| "发布信息无效".to_owned())?;
        let checked_at = self.catalog.lock().await.checked_at;
        Ok(json!({
            "schema":1,
            "checkedAt":checked_at,
            "platform":match platform { Platform::Ios => "iOS", Platform::Harmony => "HarmonyOS", Platform::Android => "Android" },
            "releases":releases
        }))
    }

    pub async fn check(&self, current: &str) -> Result<Value, String> {
        let current = Version::parse(current).map_err(|_| "更新版本无效".to_owned())?;
        let catalog = self.catalog().await?;
        let release = catalog
            .check_android(&current)
            .map_err(|_| "发布信息已变化或缺少校验信息，请重新检查更新".to_owned())?
            .map(serde_json::to_value)
            .transpose()
            .map_err(|_| "发布信息无效".to_owned())?;
        Ok(json!({"supported":true,"release":release}))
    }

    pub async fn prepare(&self, package: Package) -> Result<Value, String> {
        package.validate().map_err(|_| "更新请求无效".to_owned())?;
        let catalog = self.catalog().await?;
        if !catalog.contains_android(&package) {
            return Err("发布信息已变化或缺少校验信息，请重新检查更新".into());
        }
        self.ensure_open()?;
        fs::create_dir_all(&self.directory)
            .await
            .map_err(|_| "无法准备更新缓存目录".to_owned())?;
        set_private_directory(&self.directory).await;
        let id = hex::encode(Sha256::digest(
            format!("{}:{}", package.version, package.sha256).as_bytes(),
        ));
        let now = SystemTime::now();
        let mut jobs = self.jobs.lock().await;
        self.cleanup_locked(&mut jobs).await;
        if let Some(job) = jobs.get(&id) {
            let state = job.state.lock().await;
            if state.state != "failed" {
                *job.used.lock().await = now;
                return Ok(self.status_value(job, &state));
            }
        }
        let mut downloading = false;
        for job in jobs.values() {
            if job.state.lock().await.state == "downloading" {
                downloading = true;
                break;
            }
        }
        if downloading {
            return Err("电脑正在下载其他更新，请稍后重试".into());
        }
        jobs.remove(&id);
        while jobs.len() >= MAX_JOBS {
            let mut oldest: Option<(String, SystemTime)> = None;
            for (key, job) in jobs.iter() {
                if job.readers.load(Ordering::Acquire) != 0 {
                    continue;
                }
                let state = job.state.lock().await;
                if state.state == "downloading" {
                    continue;
                }
                let used = *job.used.lock().await;
                if oldest.as_ref().is_none_or(|(_, current)| used < *current) {
                    oldest = Some((key.clone(), used));
                }
            }
            let Some((key, _)) = oldest else {
                return Err("电脑正在传送更新，请稍后重试".into());
            };
            jobs.remove(&key);
        }
        let job = Arc::new(Job {
            id: id.clone(),
            package,
            state: Mutex::new(JobState {
                state: "downloading",
                error: String::new(),
            }),
            used: Mutex::new(now),
            readers: AtomicUsize::new(0),
            downloaded: AtomicU64::new(0),
            changed: Notify::new(),
        });
        jobs.insert(id, job.clone());
        drop(jobs);
        let service = self.clone();
        tokio::spawn({
            let worker = job.clone();
            async move { service.download_job(worker).await }
        });
        Ok(self.status_for(&job).await)
    }

    async fn download_job(&self, job: Arc<Job>) {
        let staging = self.directory.join(format!("{}.part", job.id));
        let target = self.directory.join(format!("{}.apk", job.id));
        let result = self
            .shutdown
            .run_until_cancelled(self.download_to_file(&job, &staging, &target))
            .await
            .unwrap_or_else(|| Err("网关正在关闭".into()));
        let _ = fs::remove_file(&staging).await;
        let mut state = job.state.lock().await;
        match result {
            Ok(()) => {
                state.state = "ready";
                state.error.clear();
            }
            Err(error) => {
                state.state = "failed";
                state.error = error;
                let _ = fs::remove_file(&target).await;
            }
        }
        *job.used.lock().await = SystemTime::now();
        job.changed.notify_waiters();
    }

    async fn download_to_file(
        &self,
        job: &Arc<Job>,
        staging: &FsPath,
        target: &FsPath,
    ) -> Result<(), String> {
        self.ensure_open()?;
        let response = self.open_asset(&job.package.version).await?;
        if response.status() != reqwest::StatusCode::OK
            || response
                .headers()
                .get(CONTENT_ENCODING)
                .is_some_and(|value| value.as_bytes() != b"identity")
        {
            return Err("安装包下载响应无效".into());
        }
        if let Some(length) = response.headers().get(CONTENT_LENGTH) {
            let length = length
                .to_str()
                .ok()
                .and_then(|value| value.parse::<u64>().ok());
            if length != Some(job.package.size) {
                return Err("安装包大小与发布信息不一致".into());
            }
        }
        let mut options = fs::OpenOptions::new();
        options.write(true).create_new(true);
        let mut output = options
            .open(staging)
            .await
            .map_err(|_| "电脑下载失败，请检查电脑网络和存储后重试".to_owned())?;
        set_private_file(staging).await;
        let mut digest = Sha256::new();
        let mut count = 0u64;
        let deadline = Instant::now() + DOWNLOAD_SECONDS;
        let mut stream = response.bytes_stream();
        loop {
            let chunk = match timeout_at(deadline, stream.next()).await {
                Ok(Some(chunk)) => chunk,
                Ok(None) => break,
                Err(_) => return Err("安装包下载超时或网关已关闭".into()),
            };
            let chunk = chunk.map_err(|_| "电脑下载失败，请检查电脑网络和存储后重试".to_owned())?;
            count = count.saturating_add(chunk.len() as u64);
            if count > job.package.size {
                return Err("安装包大小与发布信息不一致".into());
            }
            output
                .write_all(&chunk)
                .await
                .map_err(|_| "电脑下载失败，请检查电脑网络和存储后重试".to_owned())?;
            digest.update(&chunk);
            job.downloaded.store(count, Ordering::Release);
            job.changed.notify_waiters();
        }
        if count != job.package.size || hex::encode(digest.finalize()) != job.package.sha256 {
            return Err("安装包校验失败，请重新检查更新".into());
        }
        output
            .flush()
            .await
            .map_err(|_| "电脑下载失败，请检查电脑网络和存储后重试".to_owned())?;
        output
            .sync_data()
            .await
            .map_err(|_| "电脑下载失败，请检查电脑网络和存储后重试".to_owned())?;
        drop(output);
        if fs::symlink_metadata(target).await.is_ok() {
            return Err("更新缓存无效".into());
        }
        fs::rename(staging, target)
            .await
            .map_err(|_| "电脑下载失败，请检查电脑网络和存储后重试".to_owned())
    }

    async fn open_asset(&self, version: &str) -> Result<reqwest::Response, String> {
        let mut url = Platform::Android.asset_url(version);
        for _ in 0..=MAX_REDIRECTS {
            let response = timeout(
                Duration::from_secs(15),
                self.client
                    .get(&url)
                    .header(ACCEPT, "application/octet-stream")
                    .header(ACCEPT_ENCODING, "identity")
                    .send(),
            )
            .await
            .map_err(|_| "电脑下载失败，请检查电脑网络和存储后重试".to_owned())?
            .map_err(|_| "电脑下载失败，请检查电脑网络和存储后重试".to_owned())?;
            if !response.status().is_redirection() {
                return Ok(response);
            }
            let Some(location) = response
                .headers()
                .get(LOCATION)
                .and_then(|value| value.to_str().ok())
            else {
                return Err("更新下载地址发生不允许的跳转".into());
            };
            if !redirect_allowed(location) {
                return Err("更新下载地址发生不允许的跳转".into());
            }
            url = location.to_owned();
        }
        Err("更新下载地址发生不允许的跳转".into())
    }

    pub async fn status(&self, id: &str) -> Result<Value, String> {
        let jobs = self.jobs.lock().await;
        let Some(job) = jobs.get(id) else {
            return Err("更新缓存已过期，请重新下载".into());
        };
        if expired(*job.used.lock().await) {
            return Err("更新缓存已过期，请重新下载".into());
        }
        *job.used.lock().await = SystemTime::now();
        Ok(self.status_for(job).await)
    }

    async fn status_for(&self, job: &Arc<Job>) -> Value {
        let state = job.state.lock().await;
        self.status_value(job, &state)
    }

    fn status_value(&self, job: &Job, state: &JobState) -> Value {
        json!({
            "id":job.id,
            "state":state.state,
            "downloaded":job.downloaded.load(Ordering::Acquire),
            "size":job.package.size,
            "error":state.error,
        })
    }

    async fn cleanup_locked(&self, jobs: &mut HashMap<String, Arc<Job>>) {
        let now = SystemTime::now();
        let mut remove = Vec::new();
        for (id, job) in jobs.iter() {
            let state = job.state.lock().await;
            if state.state != "downloading"
                && job.readers.load(Ordering::Acquire) == 0
                && now
                    .duration_since(*job.used.lock().await)
                    .unwrap_or_default()
                    > Duration::from_secs(CACHE_SECONDS)
            {
                remove.push(id.clone());
            }
        }
        for id in remove {
            jobs.remove(&id);
        }
        if fs::create_dir_all(&self.directory).await.is_err() {
            return;
        }
        set_private_directory(&self.directory).await;
        let retained = jobs
            .keys()
            .flat_map(|id| [format!("{id}.apk"), format!("{id}.part")])
            .collect::<std::collections::HashSet<_>>();
        let Ok(mut entries) = fs::read_dir(&self.directory).await else {
            return;
        };
        while let Ok(Some(entry)) = entries.next_entry().await {
            let name = entry.file_name().to_string_lossy().into_owned();
            let bytes = name.as_bytes();
            let valid = (name.ends_with(".apk") || name.ends_with(".part"))
                && bytes.len() == 69
                && bytes[..64].iter().all(|byte| byte.is_ascii_hexdigit());
            if valid && !retained.contains(&name) {
                let _ = fs::remove_file(entry.path()).await;
            }
        }
    }

    pub async fn download(&self, id: &str, headers: &HeaderMap) -> Result<Response, String> {
        let jobs = self.jobs.lock().await;
        let Some(job) = jobs.get(id).cloned() else {
            return Err("更新缓存已过期，请重新下载".into());
        };
        if expired(*job.used.lock().await) {
            return Err("更新缓存已过期，请重新下载".into());
        }
        let state = job.state.lock().await;
        if state.state != "ready" {
            return Err("电脑尚未完成更新下载".into());
        }
        drop(state);
        let path = self.directory.join(format!("{id}.apk"));
        let metadata = fs::symlink_metadata(&path)
            .await
            .map_err(|_| "更新缓存已变化，请重新下载".to_owned())?;
        if metadata.file_type().is_symlink() {
            return Err("更新缓存无效".into());
        }
        let mut file = fs::OpenOptions::new()
            .read(true)
            .open(&path)
            .await
            .map_err(|_| "更新缓存已变化，请重新下载".to_owned())?;
        let size = file
            .metadata()
            .await
            .map_err(|_| "更新缓存已变化，请重新下载".to_owned())?
            .len();
        if size != job.package.size {
            return Err("更新缓存已变化，请重新下载".into());
        }
        let etag = format!("\"sha256-{}\"", job.package.sha256);
        let selection = select_bytes(headers, size, &etag);
        let (status, length) = match selection {
            Selection::Full => (StatusCode::OK, size),
            Selection::Partial { start, end } => {
                file.seek(SeekFrom::Start(start))
                    .await
                    .map_err(|_| "无法读取下载快照".to_owned())?;
                (StatusCode::PARTIAL_CONTENT, end - start + 1)
            }
            Selection::Unsatisfiable => {
                return Response::builder()
                    .status(StatusCode::RANGE_NOT_SATISFIABLE)
                    .header(header::CONTENT_RANGE, format!("bytes */{size}"))
                    .header(header::ACCEPT_RANGES, "bytes")
                    .header(header::ETAG, etag)
                    .body(Body::empty())
                    .map_err(|_| "无法生成下载响应".to_owned());
            }
        };
        let start = match selection {
            Selection::Partial { start, .. } => start,
            Selection::Full | Selection::Unsatisfiable => 0,
        };
        if status == StatusCode::OK {
            file.seek(SeekFrom::Start(start))
                .await
                .map_err(|_| "无法读取下载快照".to_owned())?;
        }
        job.readers.fetch_add(1, Ordering::AcqRel);
        *job.used.lock().await = SystemTime::now();
        let lease = ReaderLease(job.clone());
        let stream = ReaderStream::with_capacity(file.take(length), 64 * 1024).map(move |chunk| {
            let _lease = &lease;
            chunk
        });
        let name = Platform::Android.asset_name(&job.package.version);
        let filename =
            percent_encoding::utf8_percent_encode(&name, percent_encoding::NON_ALPHANUMERIC);
        let mut builder = Response::builder()
            .status(status)
            .header(header::ACCEPT_RANGES, "bytes")
            .header(
                header::CONTENT_TYPE,
                "application/vnd.android.package-archive",
            )
            .header(
                header::CONTENT_DISPOSITION,
                format!("attachment; filename*=UTF-8''{filename}"),
            )
            .header(header::ETAG, etag)
            .header(header::CONTENT_LENGTH, length);
        if let Selection::Partial { start, end } = selection {
            builder = builder.header(header::CONTENT_RANGE, format!("bytes {start}-{end}/{size}"));
        }
        builder
            .body(Body::from_stream(stream))
            .map_err(|_| "无法生成下载响应".to_owned())
    }
}

fn expired(used: SystemTime) -> bool {
    SystemTime::now().duration_since(used).unwrap_or_default() > Duration::from_secs(CACHE_SECONDS)
}

async fn set_private_file(_path: &FsPath) {
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        let _ = fs::set_permissions(_path, std::fs::Permissions::from_mode(0o600)).await;
    }
}

async fn set_private_directory(_path: &FsPath) {
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        let _ = fs::set_permissions(_path, std::fs::Permissions::from_mode(0o700)).await;
    }
}

fn redirect_allowed(raw: &str) -> bool {
    let Ok(url) = url::Url::parse(raw) else {
        return false;
    };
    url.scheme() == "https"
        && url.username().is_empty()
        && url.password().is_none()
        && matches!(url.port(), None | Some(443))
        && matches!(
            url.host_str(),
            Some(
                "github.com"
                    | "objects.githubusercontent.com"
                    | "release-assets.githubusercontent.com"
                    | "github-releases.githubusercontent.com"
            )
        )
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Selection {
    Full,
    Partial { start: u64, end: u64 },
    Unsatisfiable,
}

fn select_bytes(headers: &HeaderMap, size: u64, etag: &str) -> Selection {
    let mut validators = headers.get_all(header::IF_RANGE).iter();
    if validators
        .next()
        .is_some_and(|value| value.as_bytes() != etag.as_bytes())
        || validators.next().is_some()
    {
        return Selection::Full;
    }
    let mut ranges = headers.get_all(header::RANGE).iter();
    let Some((first, last)) = ranges
        .next()
        .and_then(|value| value.to_str().ok())
        .and_then(|value| value.strip_prefix("bytes="))
        .and_then(|range| range.split_once('-'))
    else {
        return Selection::Full;
    };
    if ranges.next().is_some()
        || (first.is_empty() && last.is_empty())
        || !first
            .bytes()
            .chain(last.bytes())
            .all(|digit| digit.is_ascii_digit())
    {
        return Selection::Full;
    }
    if size == 0 || first.len() > 20 || last.len() > 20 {
        return Selection::Unsatisfiable;
    }
    let number = |digits: &str| digits.parse::<u64>().unwrap_or(u64::MAX);
    let (start, end) = if first.is_empty() {
        (size.saturating_sub(number(last)), size - 1)
    } else {
        (number(first), number(last).min(size - 1))
    };
    if start > end {
        Selection::Unsatisfiable
    } else {
        Selection::Partial { start, end }
    }
}

pub async fn check(State(service): State<Shared>, Query(query): Query<CheckQuery>) -> Response {
    match service.mobile_updates.check(&query.current).await {
        Ok(value) => Json(value).into_response(),
        Err(message) => super::api::error(StatusCode::BAD_REQUEST, &message),
    }
}

pub async fn prepare(State(service): State<Shared>, Json(value): Json<Value>) -> Response {
    let package = match serde_json::from_value::<Package>(value) {
        Ok(package) => package,
        Err(_) => return super::api::error(StatusCode::BAD_REQUEST, "更新请求无效"),
    };
    match service.mobile_updates.prepare(package).await {
        Ok(value) => Json(value).into_response(),
        Err(message) => super::api::error(StatusCode::BAD_REQUEST, &message),
    }
}

pub async fn status(State(service): State<Shared>, Path(id): Path<String>) -> Response {
    if id.len() != 64
        || !id
            .bytes()
            .all(|byte| byte.is_ascii_hexdigit() && !byte.is_ascii_uppercase())
    {
        return super::api::error(StatusCode::BAD_REQUEST, "更新缓存标识无效");
    }
    match service.mobile_updates.status(&id).await {
        Ok(value) => Json(value).into_response(),
        Err(message) => super::api::error(StatusCode::BAD_REQUEST, &message),
    }
}

pub async fn download(
    State(service): State<Shared>,
    Path(id): Path<String>,
    headers: HeaderMap,
) -> Response {
    if id.len() != 64
        || !id
            .bytes()
            .all(|byte| byte.is_ascii_hexdigit() && !byte.is_ascii_uppercase())
    {
        return super::api::error(StatusCode::BAD_REQUEST, "更新缓存标识无效");
    }
    match service.mobile_updates.download(&id, &headers).await {
        Ok(response) => response,
        Err(message) => super::api::error(StatusCode::BAD_REQUEST, &message),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn redirect_allowlist_rejects_credentials_ports_and_hosts() {
        assert!(!redirect_allowed("http://github.com/x"));
        assert!(!redirect_allowed("https://github.com.evil.test/x"));
        assert!(!redirect_allowed("https://user@github.com/x"));
        assert!(!redirect_allowed("https://github.com:8443/x"));
        assert!(redirect_allowed(
            "https://release-assets.githubusercontent.com/fixture"
        ));
    }

    #[test]
    fn byte_range_selection_matches_gateway_download_contract() {
        let mut headers = HeaderMap::new();
        headers.insert(header::RANGE, "bytes=2-6".parse().unwrap());
        assert_eq!(
            select_bytes(&headers, 10, "\"etag\""),
            Selection::Partial { start: 2, end: 6 }
        );
        headers.insert(header::RANGE, "bytes=10-".parse().unwrap());
        assert_eq!(
            select_bytes(&headers, 10, "\"etag\""),
            Selection::Unsatisfiable
        );
        headers.insert(header::RANGE, "bytes=2-6,8-9".parse().unwrap());
        assert_eq!(select_bytes(&headers, 10, "\"etag\""), Selection::Full);
    }

    #[tokio::test]
    async fn cached_apk_download_keeps_etag_range_and_reader_lease() {
        let root = tempfile::tempdir().unwrap();
        let shutdown = tokio_util::sync::CancellationToken::new();
        let service = MobileUpdates::new(root.path(), shutdown.clone());
        tokio::task::yield_now().await;
        service.ensure_open().unwrap();
        let payload = b"0123456789";
        let digest = hex::encode(Sha256::digest(payload));
        let id = "a".repeat(64);
        fs::create_dir_all(&service.directory).await.unwrap();
        fs::write(service.directory.join(format!("{id}.apk")), payload)
            .await
            .unwrap();
        let job = Arc::new(Job {
            id: id.clone(),
            package: Package {
                version: "2.0.3".into(),
                size: payload.len() as u64,
                sha256: digest.clone(),
            },
            state: Mutex::new(JobState {
                state: "ready",
                error: String::new(),
            }),
            used: Mutex::new(SystemTime::now()),
            readers: AtomicUsize::new(0),
            downloaded: AtomicU64::new(payload.len() as u64),
            changed: Notify::new(),
        });
        service.jobs.lock().await.insert(id.clone(), job.clone());

        let mut headers = HeaderMap::new();
        headers.insert(header::RANGE, "bytes=2-6".parse().unwrap());
        let response = service.download(&id, &headers).await.unwrap();
        assert_eq!(response.status(), StatusCode::PARTIAL_CONTENT);
        assert_eq!(response.headers()[header::CONTENT_RANGE], "bytes 2-6/10");
        assert_eq!(
            response.headers()[header::ETAG],
            format!("\"sha256-{digest}\"")
        );
        let body = axum::body::to_bytes(response.into_body(), 32)
            .await
            .unwrap();
        assert_eq!(&body[..], b"23456");
        assert_eq!(job.readers.load(Ordering::Acquire), 0);

        let mut stale = HeaderMap::new();
        stale.insert(header::RANGE, "bytes=2-6".parse().unwrap());
        stale.insert(header::IF_RANGE, "\"stale\"".parse().unwrap());
        let response = service.download(&id, &stale).await.unwrap();
        assert_eq!(response.status(), StatusCode::OK);
        let body = axum::body::to_bytes(response.into_body(), 32)
            .await
            .unwrap();
        assert_eq!(&body[..], payload);
        shutdown.cancel();
        assert!(service.ensure_open().is_err());
    }
}
