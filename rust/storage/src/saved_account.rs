use crate::{account_index::LegacyAccountRow, unique_json_object};
use anyhow::{Context, Result, ensure};
use base64::{Engine, engine::general_purpose::URL_SAFE_NO_PAD};
use serde_json::Value;
use std::collections::HashMap;
use std::fs::{self, File, OpenOptions};
use std::io::Read;
use std::ops::Deref;
use std::path::{Path, PathBuf};
use time::{OffsetDateTime, format_description::well_known::Rfc3339};
use url::{Host, Url};
use zeroize::{Zeroize, Zeroizing};

const MAX_INDEX_BYTES: u64 = 1024 * 1024;
const MAX_AUTH_BYTES: u64 = 4 * 1024 * 1024;
const MAX_ROWS: usize = 1_000;
#[cfg(windows)]
const FILE_FLAG_OPEN_REPARSE_POINT: u32 = 0x0020_0000;
#[cfg(windows)]
const FILE_FLAG_BACKUP_SEMANTICS: u32 = 0x0200_0000;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum LegacyCredentialState {
    Verified,
    Unavailable,
}

// Borrow only for the duration of a verified row. The desktop can bind a
// selection to this read without keeping a second collection of credentials.
pub enum LegacyCredential<'a> {
    ChatGpt(&'a LegacyChatGptAccount),
    Api(&'a LegacyApiAccount),
}

pub struct LegacyTokenOwner {
    account_id: String,
    subject: String,
    email: String,
}

impl LegacyTokenOwner {
    pub fn account_id(&self) -> &str {
        &self.account_id
    }

    pub fn subject(&self) -> &str {
        &self.subject
    }

    pub fn email(&self) -> &str {
        &self.email
    }
}

pub struct LegacyChatGptAccount {
    id: String,
    name: String,
    email: String,
    owner: LegacyTokenOwner,
    auth_json: SecretBytes,
    native_login: bool,
}

pub struct LegacyApiAccount {
    id: String,
    name: String,
    base_url: String,
    model: Option<String>,
    api_key: SecretText,
}

impl LegacyApiAccount {
    pub fn id(&self) -> &str {
        &self.id
    }

    pub fn name(&self) -> &str {
        &self.name
    }

    pub fn base_url(&self) -> &str {
        &self.base_url
    }

    pub fn model(&self) -> Option<&str> {
        self.model.as_deref()
    }

    pub fn api_key(&self) -> &str {
        self.api_key.as_str()
    }
}

impl LegacyChatGptAccount {
    pub fn id(&self) -> &str {
        &self.id
    }

    pub fn name(&self) -> &str {
        &self.name
    }

    pub fn email(&self) -> &str {
        &self.email
    }

    pub fn owner(&self) -> &LegacyTokenOwner {
        &self.owner
    }

    pub fn auth_json(&self) -> &[u8] {
        self.auth_json.as_bytes()
    }

    // A matching ID token identifies the saved row for display. To install a
    // native login require the complete file-backed ChatGPT credential shape.
    pub fn native_login(&self) -> Result<&[u8]> {
        ensure!(self.native_login, "旧账号登录不完整");
        Ok(self.auth_json())
    }

    fn validate_native_login(auth: &Value) -> Result<()> {
        let fields = auth.as_object().context("旧账号登录格式无效")?;
        ensure!(
            fields.keys().all(|key| matches!(
                key.as_str(),
                "auth_mode" | "OPENAI_API_KEY" | "tokens" | "last_refresh"
            )) && fields.get("OPENAI_API_KEY").is_none_or(Value::is_null)
                && fields.get("auth_mode").is_none_or(|mode| mode == "chatgpt")
                && fields
                    .get("last_refresh")
                    .and_then(Value::as_str)
                    .is_some_and(|time| OffsetDateTime::parse(time, &Rfc3339).is_ok()),
            "旧账号登录方式不受支持"
        );
        let tokens = auth["tokens"].as_object().context("旧账号登录格式无效")?;
        ensure!(
            tokens.keys().all(|key| matches!(
                key.as_str(),
                "account_id" | "id_token" | "access_token" | "refresh_token"
            )) && ["access_token", "refresh_token"].iter().all(|key| {
                tokens
                    .get(*key)
                    .and_then(Value::as_str)
                    .is_some_and(|token| {
                        !token.is_empty() && token.bytes().all(|b| b.is_ascii_graphic())
                    })
            }),
            "旧账号登录不完整"
        );
        Ok(())
    }
}

struct SecretBytes(Zeroizing<Vec<u8>>);

struct SecretText(Zeroizing<String>);

impl SecretText {
    fn new(value: String) -> Self {
        Self(Zeroizing::new(value))
    }

    fn as_str(&self) -> &str {
        self.0.as_str()
    }
}

struct SensitiveJson(Value);

impl Deref for SensitiveJson {
    type Target = Value;

    fn deref(&self) -> &Self::Target {
        &self.0
    }
}

impl Drop for SensitiveJson {
    fn drop(&mut self) {
        clear_json(std::mem::replace(&mut self.0, Value::Null));
    }
}

struct VerifiedAccountIndex {
    accounts_dir: PathBuf,
    accounts_identity: FileIdentity,
    index_path: PathBuf,
    index_identity: FileIdentity,
    index: SensitiveJson,
}

impl VerifiedAccountIndex {
    fn open(accounts_dir: &Path) -> Result<Self> {
        let (accounts_dir, accounts_identity) = canonical_directory(accounts_dir, "旧账号目录")?;
        let index_path = accounts_dir.join("index.json");
        let (index_bytes, index_identity) =
            read_verified_regular_file(&index_path, MAX_INDEX_BYTES, "旧账号索引")?;
        let fields = unique_json_object(std::str::from_utf8(&index_bytes)?)?;
        let rows: Vec<&serde_json::value::RawValue> =
            serde_json::from_str(fields.get("accounts").context("旧账号列表格式无效")?.get())?;
        ensure!(rows.len() <= MAX_ROWS, "旧账号列表超过数量限制");
        for row in rows {
            unique_json_object(row.get())?;
        }
        let index = SensitiveJson(
            serde_json::from_slice(index_bytes.as_slice()).context("旧账号索引格式无效")?,
        );
        Ok(Self {
            accounts_dir,
            accounts_identity,
            index_path,
            index_identity,
            index,
        })
    }

    fn row(&self, id: &str, kind: &str) -> Result<&serde_json::Map<String, Value>> {
        validate_id(id)?;
        let rows = self
            .index
            .get("accounts")
            .and_then(Value::as_array)
            .context("旧账号列表格式无效")?;
        let mut matches = rows
            .iter()
            .filter(|row| row.get("id").and_then(Value::as_str) == Some(id));
        let row = matches.next().context("账号不存在，请刷新列表")?;
        ensure!(matches.next().is_none(), "旧账号标识重复");
        let row = row.as_object().context("旧账号记录格式无效")?;
        ensure!(
            row.get("kind").and_then(Value::as_str) == Some(kind),
            "旧账号类型与凭据不一致"
        );
        Ok(row)
    }

    fn verify(&self) -> Result<()> {
        verify_directory_identity(&self.accounts_dir, &self.accounts_identity, "旧账号目录")?;
        verify_file_identity(
            &self.index_path,
            &self.index_identity,
            MAX_INDEX_BYTES,
            "旧账号索引",
        )
    }
}

impl SecretBytes {
    fn new(bytes: Vec<u8>) -> Self {
        Self(Zeroizing::new(bytes))
    }

    fn as_bytes(&self) -> &[u8] {
        self.0.as_slice()
    }
}

pub fn read_legacy_chatgpt_account(accounts_dir: &Path, id: &str) -> Result<LegacyChatGptAccount> {
    let index = VerifiedAccountIndex::open(accounts_dir)?;
    let account = read_chatgpt_from_index(&index, id)?;
    index.verify()?;
    Ok(account)
}

fn read_chatgpt_from_index(index: &VerifiedAccountIndex, id: &str) -> Result<LegacyChatGptAccount> {
    index.verify()?;
    let row = index.row(id, "chatgpt")?;
    let name = bounded_text(row.get("name"), 320, "旧账号名称")?;
    ensure!(!name.trim().is_empty(), "旧账号名称无效");
    let email = bounded_text(row.get("email"), 320, "旧账号邮箱")?;
    let owner = parse_index_owner(row.get("tokenOwner"))?;
    ensure!(
        row.get("accountId").and_then(Value::as_str) == Some(owner.account_id())
            && email == owner.email(),
        "旧账号身份字段不一致"
    );

    let (account_dir, account_dir_identity) =
        canonical_directory(&index.accounts_dir.join(id), "旧账号档案目录")?;
    ensure!(
        account_dir.parent() == Some(index.accounts_dir.as_path()),
        "旧账号档案目录越界"
    );
    let auth_path = account_dir.join("auth.json");
    let (auth_bytes, auth_identity) =
        read_verified_regular_file(&auth_path, MAX_AUTH_BYTES, "旧账号凭据")?;
    let mut auth_json = Zeroizing::new(auth_bytes);
    let fields = unique_json_object(std::str::from_utf8(&auth_json)?)?;
    unique_json_object(fields.get("tokens").context("旧账号缺少官方 token")?.get())?;
    let auth =
        SensitiveJson(serde_json::from_slice(auth_json.as_slice()).context("旧账号凭据格式无效")?);
    let auth_owner = token_owner_from_auth(&auth)?;
    ensure!(
        same_owner(&owner, &auth_owner),
        "旧账号凭据身份与档案不一致"
    );

    verify_directory_identity(&account_dir, &account_dir_identity, "旧账号档案目录")?;
    verify_file_identity(&auth_path, &auth_identity, MAX_AUTH_BYTES, "旧账号凭据")?;

    Ok(LegacyChatGptAccount {
        id: id.to_owned(),
        name,
        email,
        owner,
        auth_json: SecretBytes::new(std::mem::take(&mut *auth_json)),
        native_login: LegacyChatGptAccount::validate_native_login(&auth).is_ok(),
    })
}

pub fn read_legacy_api_account(accounts_dir: &Path, id: &str) -> Result<LegacyApiAccount> {
    let index = VerifiedAccountIndex::open(accounts_dir)?;
    let account = read_api_from_index(&index, id)?;
    index.verify()?;
    Ok(account)
}

fn read_api_from_index(index: &VerifiedAccountIndex, id: &str) -> Result<LegacyApiAccount> {
    index.verify()?;
    let row = index.row(id, "api")?;
    let name = bounded_text(row.get("name"), 320, "旧账号名称")?;
    ensure!(!name.trim().is_empty(), "旧账号名称无效");
    let base_url = validated_api_base_url(row.get("baseUrl"))?;
    let model = match row.get("model") {
        None | Some(Value::Null) => None,
        Some(value) => Some(bounded_text(Some(value), 320, "旧账号模型")?),
    };

    let (account_dir, account_dir_identity) =
        canonical_directory(&index.accounts_dir.join(id), "旧账号档案目录")?;
    ensure!(
        account_dir.parent() == Some(index.accounts_dir.as_path()),
        "旧账号档案目录越界"
    );
    let api_path = account_dir.join("api.json");
    let (api_bytes, api_identity) =
        read_verified_regular_file(&api_path, MAX_AUTH_BYTES, "旧 API 凭据")?;
    let api_json = Zeroizing::new(api_bytes);
    unique_json_object(std::str::from_utf8(&api_json)?)?;
    let api =
        SensitiveJson(serde_json::from_slice(api_json.as_slice()).context("旧 API 凭据格式无效")?);
    let mut api_key = Zeroizing::new(bounded_text(api.get("key"), 8192, "旧 API 密钥")?);

    verify_directory_identity(&account_dir, &account_dir_identity, "旧账号档案目录")?;
    verify_file_identity(&api_path, &api_identity, MAX_AUTH_BYTES, "旧 API 凭据")?;

    Ok(LegacyApiAccount {
        id: id.to_owned(),
        name,
        base_url,
        model,
        api_key: SecretText::new(std::mem::take(&mut *api_key)),
    })
}

pub fn read_legacy_account_credential_states(
    accounts_dir: &Path,
    rows: &[LegacyAccountRow],
) -> Result<HashMap<String, LegacyCredentialState>> {
    inspect_legacy_account_credentials(accounts_dir, rows, |_| {})
}

pub fn inspect_legacy_account_credentials(
    accounts_dir: &Path,
    rows: &[LegacyAccountRow],
    mut inspect: impl FnMut(LegacyCredential<'_>),
) -> Result<HashMap<String, LegacyCredentialState>> {
    if rows.is_empty() {
        return Ok(HashMap::new());
    }
    let index = VerifiedAccountIndex::open(accounts_dir)?;
    let mut states = HashMap::with_capacity(rows.len());
    for row in rows {
        let verified = match row.kind.as_str() {
            "chatgpt" => read_chatgpt_from_index(&index, &row.id).is_ok_and(|account| {
                let matches = account.name() == row.name
                    && row
                        .email
                        .as_deref()
                        .is_none_or(|email| account.email() == email);
                if matches {
                    inspect(LegacyCredential::ChatGpt(&account));
                }
                matches
            }),
            "api" => read_api_from_index(&index, &row.id).is_ok_and(|account| {
                let matches = account.name() == row.name && account.model() == row.model.as_deref();
                if matches {
                    inspect(LegacyCredential::Api(&account));
                }
                matches
            }),
            _ => false,
        };
        states.insert(
            row.id.clone(),
            if verified {
                LegacyCredentialState::Verified
            } else {
                LegacyCredentialState::Unavailable
            },
        );
    }
    index.verify()?;
    Ok(states)
}

fn validated_api_base_url(value: Option<&Value>) -> Result<String> {
    let value = bounded_text(value, 2000, "旧 API 地址")?;
    normalize_api_url(&value).context("旧 API 地址无效")
}

pub(super) fn normalize_api_url(value: &str) -> Result<String> {
    ensure!(
        value.chars().count() <= 2000
            && !value.chars().any(|c| c.is_whitespace() || c.is_control())
            && !value.contains('\\'),
        "API 地址无效"
    );
    let parsed = Url::parse(value).context("API 地址无效")?;
    ensure!(
        parsed.username().is_empty()
            && parsed.password().is_none()
            && parsed.query().is_none()
            && parsed.fragment().is_none(),
        "API 地址包含不支持的字段"
    );
    let loopback = match parsed.host() {
        Some(Host::Domain(host)) => host.eq_ignore_ascii_case("localhost"),
        Some(Host::Ipv4(host)) => host == std::net::Ipv4Addr::LOCALHOST,
        Some(Host::Ipv6(host)) => host.is_loopback(),
        None => false,
    };
    ensure!(
        parsed.scheme() == "https" || (parsed.scheme() == "http" && loopback),
        "API 地址须为 HTTPS，本机服务才可使用 HTTP"
    );
    Ok(parsed.to_string().trim_end_matches('/').to_owned())
}

fn parse_index_owner(value: Option<&Value>) -> Result<LegacyTokenOwner> {
    let fields = value
        .and_then(Value::as_array)
        .context("旧账号身份标记无效")?;
    ensure!(fields.len() == 3, "旧账号身份标记无效");
    let account_id = bounded_text(fields.first(), 256, "旧账号 ID")?;
    let subject = bounded_text(fields.get(1), 512, "旧账号 subject")?;
    let email = bounded_text(fields.get(2), 320, "旧账号邮箱")?;
    Ok(LegacyTokenOwner {
        account_id,
        subject,
        email,
    })
}

fn token_owner_from_auth(auth: &Value) -> Result<LegacyTokenOwner> {
    let tokens = auth
        .get("tokens")
        .and_then(Value::as_object)
        .context("旧账号缺少官方 token")?;
    let account_id = bounded_text(tokens.get("account_id"), 256, "旧账号 ID")?;
    let id_token = Zeroizing::new(bounded_text(
        tokens.get("id_token"),
        128 * 1024,
        "旧账号 ID token",
    )?);
    let segments = id_token.split('.').collect::<Vec<_>>();
    ensure!(
        segments.len() == 3 && !segments[1].is_empty(),
        "旧账号 ID token 无效"
    );
    let payload = Zeroizing::new(
        URL_SAFE_NO_PAD
            .decode(segments[1].trim_end_matches('='))
            .context("旧账号 ID token 无效")?,
    );
    let claims =
        SensitiveJson(serde_json::from_slice(payload.as_slice()).context("旧账号身份 claim 无效")?);
    let subject = bounded_text(claims.get("sub"), 512, "旧账号 subject")?;
    let email = bounded_text(claims.get("email"), 320, "旧账号邮箱")?;
    Ok(LegacyTokenOwner {
        account_id,
        subject,
        email,
    })
}

fn same_owner(left: &LegacyTokenOwner, right: &LegacyTokenOwner) -> bool {
    left.account_id == right.account_id
        && left.subject == right.subject
        && left.email == right.email
}

fn validate_id(id: &str) -> Result<()> {
    ensure!(
        id.len() == 32
            && id
                .bytes()
                .all(|byte| byte.is_ascii_hexdigit() && !byte.is_ascii_uppercase()),
        "旧账号标识无效"
    );
    Ok(())
}

fn bounded_text(value: Option<&Value>, max_chars: usize, label: &str) -> Result<String> {
    let value = value
        .and_then(Value::as_str)
        .with_context(|| format!("{label}无效"))?;
    ensure!(
        !value.is_empty()
            && value.chars().count() <= max_chars
            && !value.chars().any(char::is_control),
        "{label}无效"
    );
    Ok(value.to_owned())
}

fn canonical_directory(path: &Path, label: &str) -> Result<(PathBuf, FileIdentity)> {
    let metadata = fs::symlink_metadata(path).with_context(|| format!("无法读取{label}"))?;
    ensure!(
        metadata.is_dir() && !is_reparse(&metadata),
        "拒绝链接或非普通{label}"
    );
    let identity = file_identity(path, &metadata)?;
    ensure!(identity.has_native_id(), "无法核验{label}身份");
    let canonical = path
        .canonicalize()
        .with_context(|| format!("无法核验{label}"))?;
    let after = fs::symlink_metadata(path).with_context(|| format!("{label}已消失"))?;
    ensure!(
        after.is_dir() && !is_reparse(&after) && identity == file_identity(path, &after)?,
        "{label}在读取期间发生变化"
    );
    Ok((canonical, identity))
}

fn read_verified_regular_file(
    path: &Path,
    limit: u64,
    label: &str,
) -> Result<(Zeroizing<Vec<u8>>, FileIdentity)> {
    let metadata = fs::symlink_metadata(path).with_context(|| format!("无法读取{label}"))?;
    ensure!(
        metadata.is_file() && !is_reparse(&metadata),
        "拒绝链接或非普通{label}"
    );
    ensure!(metadata.len() <= limit, "{label}超过大小限制");
    let before = file_identity(path, &metadata)?;
    ensure!(before.has_native_id(), "无法核验{label}身份");
    let mut options = OpenOptions::new();
    options.read(true);
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt;
        options.custom_flags(libc::O_CLOEXEC | libc::O_NOFOLLOW | libc::O_NONBLOCK);
    }
    #[cfg(windows)]
    {
        use std::os::windows::fs::OpenOptionsExt;
        options.custom_flags(FILE_FLAG_OPEN_REPARSE_POINT | FILE_FLAG_BACKUP_SEMANTICS);
    }
    let file = options
        .open(path)
        .with_context(|| format!("无法打开{label}"))?;
    let opened = file
        .metadata()
        .with_context(|| format!("无法核验{label}"))?;
    let opened_identity = file_identity_from_handle(&file)?;
    ensure!(
        opened.is_file()
            && !is_reparse(&opened)
            && opened.len() <= limit
            && opened_identity == before,
        "{label}在打开期间发生变化"
    );
    let mut bytes = Zeroizing::new(Vec::with_capacity(opened.len() as usize));
    file.take(limit + 1)
        .read_to_end(&mut bytes)
        .with_context(|| format!("无法读取{label}"))?;
    ensure!(bytes.len() as u64 <= limit, "{label}超过大小限制");
    verify_file_identity(path, &before, limit, label)?;
    Ok((bytes, before))
}

fn verify_directory_identity(path: &Path, expected: &FileIdentity, label: &str) -> Result<()> {
    let metadata = fs::symlink_metadata(path).with_context(|| format!("{label}已消失"))?;
    ensure!(
        metadata.is_dir() && !is_reparse(&metadata) && file_identity(path, &metadata)? == *expected,
        "{label}在读取期间发生变化"
    );
    Ok(())
}

fn verify_file_identity(
    path: &Path,
    expected: &FileIdentity,
    limit: u64,
    label: &str,
) -> Result<()> {
    let metadata = fs::symlink_metadata(path).with_context(|| format!("{label}已消失"))?;
    ensure!(
        metadata.is_file()
            && !is_reparse(&metadata)
            && metadata.len() <= limit
            && file_identity(path, &metadata)? == *expected,
        "{label}在读取期间发生变化"
    );
    Ok(())
}

fn is_reparse(metadata: &fs::Metadata) -> bool {
    #[cfg(windows)]
    {
        use std::os::windows::fs::MetadataExt;
        metadata.file_type().is_symlink() || metadata.file_attributes() & 0x0000_0400 != 0
    }
    #[cfg(not(windows))]
    {
        metadata.file_type().is_symlink()
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct FileIdentity {
    len: u64,
    modified: Option<std::time::SystemTime>,
    #[cfg(unix)]
    dev: u64,
    #[cfg(unix)]
    ino: u64,
    #[cfg(windows)]
    created: u64,
    #[cfg(windows)]
    volume: u32,
    #[cfg(windows)]
    index: u64,
    #[cfg(not(any(unix, windows)))]
    stable: bool,
}

impl FileIdentity {
    fn has_native_id(&self) -> bool {
        #[cfg(unix)]
        {
            true
        }
        #[cfg(windows)]
        {
            self.index != 0
        }
        #[cfg(not(any(unix, windows)))]
        {
            self.stable
        }
    }
}

fn file_identity(path: &Path, metadata: &fs::Metadata) -> Result<FileIdentity> {
    #[cfg(unix)]
    {
        let _ = path;
        use std::os::unix::fs::MetadataExt;
        Ok(FileIdentity {
            len: metadata.len(),
            modified: metadata.modified().ok(),
            dev: metadata.dev(),
            ino: metadata.ino(),
        })
    }
    #[cfg(windows)]
    {
        use std::os::windows::fs::OpenOptionsExt;
        let file = OpenOptions::new()
            .read(true)
            .custom_flags(FILE_FLAG_OPEN_REPARSE_POINT | FILE_FLAG_BACKUP_SEMANTICS)
            .open(path)
            .with_context(|| "无法打开 Windows 文件身份句柄")?;
        let opened_metadata = file.metadata()?;
        ensure!(
            !is_reparse(&opened_metadata)
                && opened_metadata.file_type().is_dir() == metadata.is_dir(),
            "拒绝链接或文件类型变化"
        );
        file_identity_from_handle(&file)
    }
    #[cfg(not(any(unix, windows)))]
    {
        let _ = path;
        Ok(FileIdentity {
            len: metadata.len(),
            modified: metadata.modified().ok(),
            stable: false,
        })
    }
}

fn file_identity_from_handle(file: &File) -> Result<FileIdentity> {
    let metadata = file.metadata()?;
    #[cfg(unix)]
    {
        use std::os::unix::fs::MetadataExt;
        Ok(FileIdentity {
            len: metadata.len(),
            modified: metadata.modified().ok(),
            dev: metadata.dev(),
            ino: metadata.ino(),
        })
    }
    #[cfg(windows)]
    {
        use std::os::windows::io::AsRawHandle;
        use windows_sys::Win32::Foundation::HANDLE;
        use windows_sys::Win32::Storage::FileSystem::{
            BY_HANDLE_FILE_INFORMATION, GetFileInformationByHandle,
        };
        ensure!(!is_reparse(&metadata), "拒绝链接或 reparse 文件");
        let mut information = std::mem::MaybeUninit::<BY_HANDLE_FILE_INFORMATION>::zeroed();
        let succeeded = unsafe {
            GetFileInformationByHandle(file.as_raw_handle() as HANDLE, information.as_mut_ptr())
        } != 0;
        ensure!(succeeded, "无法核验 Windows 文件身份");
        let information = unsafe { information.assume_init() };
        ensure!(
            !metadata.is_file() || information.nNumberOfLinks == 1,
            "拒绝多重链接的旧账号文件"
        );
        Ok(FileIdentity {
            len: metadata.len(),
            modified: metadata.modified().ok(),
            created: metadata
                .created()
                .ok()
                .and_then(|time| time.duration_since(std::time::UNIX_EPOCH).ok())
                .map(|time| time.as_nanos().min(u128::from(u64::MAX)) as u64)
                .unwrap_or_default(),
            volume: information.dwVolumeSerialNumber,
            index: (u64::from(information.nFileIndexHigh) << 32)
                | u64::from(information.nFileIndexLow),
        })
    }
    #[cfg(not(any(unix, windows)))]
    {
        Ok(FileIdentity {
            len: metadata.len(),
            modified: metadata.modified().ok(),
            stable: false,
        })
    }
}

fn clear_json(value: Value) {
    match value {
        Value::String(mut text) => text.zeroize(),
        Value::Array(values) => values.into_iter().for_each(clear_json),
        Value::Object(values) => {
            for (mut key, value) in values {
                key.zeroize();
                clear_json(value);
            }
        }
        Value::Null | Value::Bool(_) | Value::Number(_) => {}
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;
    use std::fs;

    const ACCOUNT_ID: &str = "aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa";

    fn id_token(subject: &str, email: &str) -> String {
        let payload = URL_SAFE_NO_PAD
            .encode(serde_json::to_vec(&json!({"sub":subject,"email":email})).unwrap());
        format!("header.{payload}.signature")
    }

    fn write_account(root: &Path, row: Value, auth: Value) -> PathBuf {
        let accounts = root.join("accounts");
        fs::create_dir_all(accounts.join(ACCOUNT_ID)).unwrap();
        fs::write(
            accounts.join("index.json"),
            serde_json::to_vec(&json!({"accounts":[row]})).unwrap(),
        )
        .unwrap();
        fs::write(
            accounts.join(ACCOUNT_ID).join("auth.json"),
            serde_json::to_vec(&auth).unwrap(),
        )
        .unwrap();
        accounts
    }

    fn row(kind: &str) -> Value {
        json!({
            "id":ACCOUNT_ID,
            "kind":kind,
            "name":"Fixture account",
            "email":"fixture@example.test",
            "accountId":"account-1",
            "tokenOwner":["account-1","subject-1","fixture@example.test"]
        })
    }

    fn auth(account_id: &str, subject: &str, email: &str) -> Value {
        json!({
            "tokens":{
                "account_id":account_id,
                "id_token":id_token(subject,email),
                "access_token":"fixture-secret-access",
                "refresh_token":"fixture-secret-refresh"
            }
        })
    }

    fn write_api_account(root: &Path, row: Value, key: &str) -> PathBuf {
        let accounts = root.join("accounts");
        fs::create_dir_all(accounts.join(ACCOUNT_ID)).unwrap();
        fs::write(
            accounts.join("index.json"),
            serde_json::to_vec(&json!({"accounts":[row]})).unwrap(),
        )
        .unwrap();
        fs::write(
            accounts.join(ACCOUNT_ID).join("api.json"),
            serde_json::to_vec(&json!({"key":key})).unwrap(),
        )
        .unwrap();
        accounts
    }

    fn api_row(base_url: &str, model: &str) -> Value {
        json!({
            "id":ACCOUNT_ID,
            "kind":"api",
            "name":"Fixture API",
            "baseUrl":base_url,
            "model":model
        })
    }

    #[test]
    fn reads_one_verified_api_credential_without_serializing_the_key() -> Result<()> {
        let root = tempfile::tempdir()?;
        let accounts = write_api_account(
            root.path(),
            api_row("https://api.example.test/v1/", "model-x"),
            "fixture-secret-api-key",
        );
        let credential = read_legacy_api_account(&accounts, ACCOUNT_ID)?;
        assert_eq!(credential.id(), ACCOUNT_ID);
        assert_eq!(credential.name(), "Fixture API");
        assert_eq!(credential.base_url(), "https://api.example.test/v1");
        assert_eq!(credential.model(), Some("model-x"));
        assert_eq!(credential.api_key(), "fixture-secret-api-key");
        Ok(())
    }

    #[test]
    fn accepts_http_only_for_local_api_services() -> Result<()> {
        for base_url in [
            "http://localhost:8000/v1",
            "http://127.0.0.1:8000/v1",
            "http://[::1]:8000/v1",
        ] {
            let root = tempfile::tempdir()?;
            let accounts = write_api_account(
                root.path(),
                api_row(base_url, "model-x"),
                "fixture-secret-api-key",
            );
            assert_eq!(
                read_legacy_api_account(&accounts, ACCOUNT_ID)?.base_url(),
                base_url
            );
        }
        Ok(())
    }

    #[test]
    fn rejects_non_api_duplicate_and_invalid_api_archive_rows() -> Result<()> {
        let root = tempfile::tempdir()?;
        let accounts = write_api_account(root.path(), row("chatgpt"), "fixture-secret-api-key");
        assert!(read_legacy_api_account(&accounts, ACCOUNT_ID).is_err());
        assert!(read_legacy_api_account(&accounts, "../outside").is_err());

        fs::write(
            accounts.join("index.json"),
            serde_json::to_vec(
                &json!({"accounts":[api_row("https://api.example.test/v1", "model-x"),api_row("https://api.example.test/v1", "model-x")]}),
            )?,
        )?;
        assert!(read_legacy_api_account(&accounts, ACCOUNT_ID).is_err());

        fs::write(
            accounts.join("index.json"),
            serde_json::to_vec(
                &json!({"accounts":[{"id":ACCOUNT_ID,"kind":"api","name":"Fixture API","model":"model-x"}]}),
            )?,
        )?;
        assert!(read_legacy_api_account(&accounts, ACCOUNT_ID).is_err());
        Ok(())
    }

    #[test]
    fn rejects_unsafe_api_urls_and_invalid_keys() -> Result<()> {
        for base_url in [
            "http://api.example.test/v1",
            "https://user:password@api.example.test/v1",
            "https://api.example.test/v1?token=private",
            "https://api.example.test/v1#fragment",
            "https://api.example.test/v 1",
        ] {
            let root = tempfile::tempdir()?;
            let accounts = write_api_account(
                root.path(),
                api_row(base_url, "model-x"),
                "fixture-secret-api-key",
            );
            assert!(read_legacy_api_account(&accounts, ACCOUNT_ID).is_err());
        }

        for key in [String::new(), "bad\nkey".into(), "x".repeat(8193)] {
            let root = tempfile::tempdir()?;
            let accounts = write_api_account(
                root.path(),
                api_row("https://api.example.test/v1", "model-x"),
                &key,
            );
            assert!(read_legacy_api_account(&accounts, ACCOUNT_ID).is_err());
        }

        let root = tempfile::tempdir()?;
        let accounts = write_api_account(
            root.path(),
            api_row("https://api.example.test/v1", "model-x"),
            "fixture-secret-api-key",
        );
        fs::write(
            accounts.join(ACCOUNT_ID).join("api.json"),
            br#"{"other":"not-a-key"}"#,
        )?;
        assert!(read_legacy_api_account(&accounts, ACCOUNT_ID).is_err());
        Ok(())
    }

    #[cfg(unix)]
    #[test]
    fn rejects_linked_api_credential_files() -> Result<()> {
        use std::os::unix::fs::symlink;

        let root = tempfile::tempdir()?;
        let accounts = write_api_account(
            root.path(),
            api_row("https://api.example.test/v1", "model-x"),
            "fixture-secret-api-key",
        );
        let api_path = accounts.join(ACCOUNT_ID).join("api.json");
        let moved_api = root.path().join("moved-api.json");
        fs::rename(&api_path, &moved_api)?;
        symlink(moved_api, &api_path)?;
        assert!(read_legacy_api_account(&accounts, ACCOUNT_ID).is_err());
        Ok(())
    }

    #[test]
    fn reads_one_verified_chatgpt_credential_without_debug_or_serialization() -> Result<()> {
        let root = tempfile::tempdir()?;
        let accounts = write_account(
            root.path(),
            row("chatgpt"),
            auth("account-1", "subject-1", "fixture@example.test"),
        );
        let credential = read_legacy_chatgpt_account(&accounts, ACCOUNT_ID)?;
        assert_eq!(credential.id(), ACCOUNT_ID);
        assert_eq!(credential.name(), "Fixture account");
        assert_eq!(credential.email(), "fixture@example.test");
        assert_eq!(credential.owner().account_id(), "account-1");
        assert_eq!(credential.owner().subject(), "subject-1");
        assert!(
            credential
                .auth_json()
                .windows(b"fixture-secret-access".len())
                .any(|value| { value == b"fixture-secret-access" })
        );
        assert!(serde_json::from_slice::<Value>(credential.auth_json()).is_ok());
        Ok(())
    }

    #[test]
    fn rejects_untrusted_identity_rows_and_non_chatgpt_accounts() -> Result<()> {
        let root = tempfile::tempdir()?;
        let accounts = write_account(
            root.path(),
            row("api"),
            auth("account-1", "subject-1", "fixture@example.test"),
        );
        assert!(read_legacy_chatgpt_account(&accounts, ACCOUNT_ID).is_err());
        assert!(read_legacy_chatgpt_account(&accounts, "../outside").is_err());

        let accounts = write_account(
            root.path(),
            row("chatgpt"),
            auth("other-account", "subject-1", "fixture@example.test"),
        );
        assert!(read_legacy_chatgpt_account(&accounts, ACCOUNT_ID).is_err());

        let mut mismatched_email = row("chatgpt");
        mismatched_email["email"] = json!("other@example.test");
        let accounts = write_account(
            root.path(),
            mismatched_email,
            auth("account-1", "subject-1", "fixture@example.test"),
        );
        assert!(read_legacy_chatgpt_account(&accounts, ACCOUNT_ID).is_err());
        Ok(())
    }

    #[test]
    fn rejects_missing_or_malformed_token_owner() -> Result<()> {
        let root = tempfile::tempdir()?;
        let mut missing_owner = row("chatgpt");
        missing_owner.as_object_mut().unwrap().remove("tokenOwner");
        let accounts = write_account(
            root.path(),
            missing_owner,
            auth("account-1", "subject-1", "fixture@example.test"),
        );
        assert!(read_legacy_chatgpt_account(&accounts, ACCOUNT_ID).is_err());

        let mut malformed_owner = row("chatgpt");
        malformed_owner["tokenOwner"] = json!(["account-1", "subject-1"]);
        let accounts = write_account(
            root.path(),
            malformed_owner,
            auth("account-1", "subject-1", "fixture@example.test"),
        );
        assert!(read_legacy_chatgpt_account(&accounts, ACCOUNT_ID).is_err());
        Ok(())
    }

    #[test]
    fn rejects_duplicate_rows_malformed_tokens_and_claim_mismatches() -> Result<()> {
        let root = tempfile::tempdir()?;
        let accounts = write_account(
            root.path(),
            row("chatgpt"),
            auth("account-1", "subject-1", "fixture@example.test"),
        );
        fs::write(
            accounts.join("index.json"),
            serde_json::to_vec(&json!({"accounts":[row("chatgpt"),row("chatgpt")]}))?,
        )?;
        assert!(read_legacy_chatgpt_account(&accounts, ACCOUNT_ID).is_err());

        fs::write(
            accounts.join("index.json"),
            serde_json::to_vec(&json!({"accounts":[row("chatgpt")]}))?,
        )?;
        let mut malformed_token = auth("account-1", "subject-1", "fixture@example.test");
        malformed_token["tokens"]["id_token"] = json!("not-a-jwt");
        fs::write(
            accounts.join(ACCOUNT_ID).join("auth.json"),
            serde_json::to_vec(&malformed_token)?,
        )?;
        assert!(read_legacy_chatgpt_account(&accounts, ACCOUNT_ID).is_err());

        let mut mismatched_claims = auth("account-1", "other-subject", "fixture@example.test");
        fs::write(
            accounts.join(ACCOUNT_ID).join("auth.json"),
            serde_json::to_vec(&mismatched_claims)?,
        )?;
        assert!(read_legacy_chatgpt_account(&accounts, ACCOUNT_ID).is_err());

        mismatched_claims = auth("account-1", "subject-1", "other@example.test");
        fs::write(
            accounts.join(ACCOUNT_ID).join("auth.json"),
            serde_json::to_vec(&mismatched_claims)?,
        )?;
        assert!(read_legacy_chatgpt_account(&accounts, ACCOUNT_ID).is_err());
        Ok(())
    }

    #[test]
    fn rejects_replaced_file_and_account_directory_identities() -> Result<()> {
        let root = tempfile::tempdir()?;
        let accounts = write_account(
            root.path(),
            row("chatgpt"),
            auth("account-1", "subject-1", "fixture@example.test"),
        );
        let index_path = accounts.join("index.json");
        let index_identity = file_identity(&index_path, &fs::symlink_metadata(&index_path)?)?;
        let replacement = root.path().join("replacement-index.json");
        fs::copy(&index_path, &replacement)?;
        fs::remove_file(&index_path)?;
        fs::rename(&replacement, &index_path)?;
        assert!(
            verify_file_identity(&index_path, &index_identity, MAX_INDEX_BYTES, "索引").is_err()
        );

        let account_path = accounts.join(ACCOUNT_ID);
        let (_, account_identity) = canonical_directory(&account_path, "档案")?;
        let moved = root.path().join("moved-account");
        fs::rename(&account_path, &moved)?;
        fs::create_dir(&account_path)?;
        assert!(verify_directory_identity(&account_path, &account_identity, "档案").is_err());
        Ok(())
    }

    #[test]
    fn rejects_oversized_indexes_and_credentials() -> Result<()> {
        let root = tempfile::tempdir()?;
        let accounts = root.path().join("accounts");
        fs::create_dir_all(accounts.join(ACCOUNT_ID))?;
        fs::write(
            accounts.join("index.json"),
            vec![b'x'; (MAX_INDEX_BYTES + 1) as usize],
        )?;
        assert!(read_legacy_chatgpt_account(&accounts, ACCOUNT_ID).is_err());

        fs::write(
            accounts.join("index.json"),
            serde_json::to_vec(&json!({"accounts":[row("chatgpt")]}))?,
        )?;
        fs::write(
            accounts.join(ACCOUNT_ID).join("auth.json"),
            vec![b'x'; (MAX_AUTH_BYTES + 1) as usize],
        )?;
        assert!(read_legacy_chatgpt_account(&accounts, ACCOUNT_ID).is_err());
        Ok(())
    }

    #[cfg(unix)]
    #[test]
    fn rejects_symlink_accounts_index_directory_and_auth() -> Result<()> {
        use std::os::unix::fs::symlink;
        let root = tempfile::tempdir()?;
        let target = root.path().join("target");
        let accounts = write_account(
            root.path(),
            row("chatgpt"),
            auth("account-1", "subject-1", "fixture@example.test"),
        );

        let linked_accounts = root.path().join("linked-accounts");
        symlink(&accounts, &linked_accounts)?;
        assert!(read_legacy_chatgpt_account(&linked_accounts, ACCOUNT_ID).is_err());

        fs::create_dir_all(&target)?;
        fs::write(
            target.join("index.json"),
            fs::read(accounts.join("index.json"))?,
        )?;
        let linked_index = root.path().join("linked-index");
        fs::create_dir_all(&linked_index)?;
        symlink(target.join("index.json"), linked_index.join("index.json"))?;
        assert!(read_legacy_chatgpt_account(&linked_index, ACCOUNT_ID).is_err());

        let linked_auth = accounts.join(ACCOUNT_ID).join("auth.json");
        let moved_auth = root.path().join("moved-auth.json");
        fs::rename(&linked_auth, &moved_auth)?;
        symlink(&moved_auth, &linked_auth)?;
        assert!(read_legacy_chatgpt_account(&accounts, ACCOUNT_ID).is_err());

        let original_dir = accounts.join(ACCOUNT_ID);
        let moved_dir = root.path().join("moved-account");
        fs::rename(&original_dir, &moved_dir)?;
        symlink(&moved_dir, &original_dir)?;
        assert!(read_legacy_chatgpt_account(&accounts, ACCOUNT_ID).is_err());
        Ok(())
    }
}
