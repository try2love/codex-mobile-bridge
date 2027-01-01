use anyhow::{Context, Result, bail, ensure};
use aws_lc_rs::{
    aead::{AES_256_GCM, Aad, LessSafeKey, Nonce, UnboundKey},
    rand::{SecureRandom, SystemRandom},
};
use sha2::{Digest, Sha256};
use std::{
    fs::{self, File, OpenOptions},
    io::{Read, Write},
    os::unix::fs::{DirBuilderExt, MetadataExt, OpenOptionsExt},
    path::{Path, PathBuf},
    sync::Arc,
};
use tempfile::NamedTempFile;
use zeroize::Zeroizing;

const MAGIC: &[u8; 4] = b"CMB1";
const LIMIT: usize = 64 * 1024;

#[cfg(target_os = "linux")]
mod secret_service;
#[cfg(target_os = "linux")]
pub(super) const KEY_FILE: &str = "zcode-key-id";
#[cfg(not(target_os = "linux"))]
pub(super) const KEY_FILE: &str = "key";

#[derive(Clone, Copy, Eq, PartialEq)]
pub(super) struct ObjectIdentity {
    device: u64,
    inode: u64,
}

pub(super) fn object(file: &File) -> Result<ObjectIdentity> {
    let metadata = file.metadata()?;
    ensure!(
        !metadata.file_type().is_symlink() && metadata.ino() != 0,
        "无法核验私有文件对象"
    );
    Ok(ObjectIdentity {
        device: metadata.dev(),
        inode: metadata.ino(),
    })
}

#[derive(Clone)]
pub(super) struct Root {
    pub(super) path: PathBuf,
    identity: ObjectIdentity,
    handle: Arc<File>,
    private: bool,
}

impl Root {
    pub(super) fn capture(path: &Path, private: bool) -> Result<Self> {
        ensure!(path.is_absolute(), "凭据资料目录必须是绝对路径");
        for ancestor in path.ancestors() {
            let metadata = fs::symlink_metadata(ancestor)?;
            ensure!(
                metadata.is_dir() && !metadata.file_type().is_symlink(),
                "凭据目录不能经过符号链接"
            );
        }
        let handle = OpenOptions::new()
            .read(true)
            .custom_flags(libc::O_NOFOLLOW | libc::O_DIRECTORY | libc::O_CLOEXEC)
            .open(path)?;
        let metadata = handle.metadata()?;
        let mask = if private { 0o077 } else { 0o022 };
        ensure!(
            metadata.uid() == unsafe { libc::geteuid() } && metadata.mode() & mask == 0,
            "凭据资料目录的所有者或权限不可信"
        );
        Ok(Self {
            path: path.to_owned(),
            identity: object(&handle)?,
            handle: Arc::new(handle),
            private,
        })
    }

    pub(super) fn verify(&self) -> Result<()> {
        let current = Self::capture(&self.path, self.private)?;
        ensure!(
            current.identity == self.identity && object(&self.handle)? == self.identity,
            "凭据资料目录对象已经变化"
        );
        Ok(())
    }

    pub(super) fn sync(&self) -> Result<()> {
        self.verify()?;
        self.handle.sync_all()?;
        self.verify()
    }

    pub(super) fn open(&self, name: &str, maximum: u64) -> Result<Option<File>> {
        ensure!(
            !name.is_empty() && !name.contains(['/', '\\']) && name != "." && name != "..",
            "凭据文件名无效"
        );
        self.verify()?;
        let path = self.path.join(name);
        let file = match OpenOptions::new()
            .read(true)
            .custom_flags(libc::O_NOFOLLOW | libc::O_CLOEXEC)
            .open(&path)
        {
            Ok(file) => file,
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => return Ok(None),
            Err(error) => return Err(error).context("无法打开私有凭据文件"),
        };
        check_file(&file, maximum)?;
        self.verify()?;
        let again = OpenOptions::new()
            .read(true)
            .custom_flags(libc::O_NOFOLLOW | libc::O_CLOEXEC)
            .open(path)?;
        check_file(&again, maximum)?;
        ensure!(
            object(&file)? == object(&again)?,
            "私有凭据文件对象已经变化"
        );
        Ok(Some(file))
    }

    pub(super) fn same_object(
        &self,
        name: &str,
        expected: ObjectIdentity,
        maximum: u64,
    ) -> Result<()> {
        let current = self.open(name, maximum)?.context("私有凭据文件已消失")?;
        ensure!(object(&current)? == expected, "私有凭据文件对象已经变化");
        Ok(())
    }
}

fn check_file(file: &File, maximum: u64) -> Result<()> {
    let metadata = file.metadata()?;
    ensure!(
        metadata.is_file()
            && metadata.uid() == unsafe { libc::geteuid() }
            && metadata.nlink() == 1
            && metadata.mode() & 0o077 == 0
            && metadata.len() <= maximum,
        "私有凭据文件的类型、所有者、链接数或权限不可信"
    );
    Ok(())
}

#[derive(Clone, Eq, PartialEq)]
pub(super) struct FileImage {
    object: ObjectIdentity,
    length: u64,
    modified: (i64, i64),
    changed: (i64, i64),
    digest: [u8; 32],
}

fn image(file: &File, bytes: &[u8]) -> Result<FileImage> {
    let metadata = file.metadata()?;
    Ok(FileImage {
        object: object(file)?,
        length: metadata.len(),
        modified: (metadata.mtime(), metadata.mtime_nsec()),
        changed: (metadata.ctime(), metadata.ctime_nsec()),
        digest: Sha256::digest(bytes).into(),
    })
}

pub(super) struct PrivateBytes {
    pub(super) bytes: Zeroizing<Vec<u8>>,
    pub(super) image: FileImage,
    _handle: Arc<File>,
}

pub(super) fn read_bytes(root: &Root, name: &str, maximum: usize) -> Result<Option<PrivateBytes>> {
    let Some(file) = root.open(name, maximum as u64)? else {
        return Ok(None);
    };
    let before = file.metadata()?;
    let mut bytes = Zeroizing::new(Vec::with_capacity(before.len() as usize));
    (&file).take(maximum as u64 + 1).read_to_end(&mut bytes)?;
    ensure!(bytes.len() <= maximum, "私有凭据文件超过大小限制");
    let snapshot = image(&file, &bytes)?;
    let after = file.metadata()?;
    ensure!(
        before.len() == after.len()
            && before.mtime() == after.mtime()
            && before.mtime_nsec() == after.mtime_nsec()
            && before.ctime() == after.ctime()
            && before.ctime_nsec() == after.ctime_nsec(),
        "私有凭据在读取期间发生变化"
    );
    root.same_object(name, snapshot.object, maximum as u64)?;
    Ok(Some(PrivateBytes {
        bytes,
        image: snapshot,
        _handle: Arc::new(file),
    }))
}

#[derive(Clone)]
pub(super) struct Vault {
    root: Root,
    directory: Option<Root>,
    key_image: Option<FileImage>,
}

impl Vault {
    pub(super) fn capture(root: &Root) -> Result<Self> {
        root.verify()?;
        let directory = match fs::symlink_metadata(root.path.join(".credential-vault")) {
            Ok(_) => Some(Root::capture(&root.path.join(".credential-vault"), true)?),
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => None,
            Err(error) => return Err(error.into()),
        };
        let key_image = directory
            .as_ref()
            .map(|directory| {
                let key = read_bytes(directory, KEY_FILE, 32)?;
                if let Some(key) = key.as_ref() {
                    ensure!(key.bytes.len() == 32, "凭据主密钥长度无效")
                }
                Ok::<_, anyhow::Error>(key.map(|key| key.image))
            })
            .transpose()?
            .flatten();
        root.verify()?;
        Ok(Self {
            root: root.clone(),
            directory,
            key_image,
        })
    }

    pub(super) fn verify(&self) -> Result<()> {
        let current = Self::capture(&self.root)?;
        ensure!(
            current
                .directory
                .as_ref()
                .map(|directory| directory.identity)
                == self.directory.as_ref().map(|directory| directory.identity)
                && current.key_image == self.key_image,
            "凭据主密钥或容器目录已经变化"
        );
        Ok(())
    }

    #[cfg(target_os = "linux")]
    pub(super) fn verify_keyring(&self) -> Result<()> {
        // A surviving key identifier alone cannot authorize an existing Relay.
        self.key().map(drop)
    }

    fn key(&self) -> Result<Zeroizing<Vec<u8>>> {
        self.verify()?;
        let directory = self.directory.as_ref().context("凭据主密钥缺失")?;
        let key = read_bytes(directory, KEY_FILE, 32)?.context("凭据主密钥缺失")?;
        ensure!(
            Some(&key.image) == self.key_image.as_ref() && key.bytes.len() == 32,
            "凭据主密钥已经变化"
        );
        #[cfg(target_os = "linux")]
        {
            let secret = secret_service::lookup(&self.root.path, &key.bytes)?;
            self.verify()?;
            Ok(secret)
        }
        #[cfg(not(target_os = "linux"))]
        Ok(key.bytes)
    }

    fn with_key(&self, create: bool) -> Result<Self> {
        self.verify()?;
        if self.key_image.is_some() {
            return Ok(self.clone());
        }
        ensure!(create, "凭据主密钥缺失，已保留原密文");
        #[cfg(target_os = "linux")]
        let _writer = {
            // Serialize first publication, including the external keyring write.
            let directory = File::open(&self.root.path)?;
            directory.try_lock().context("ZCode 登录密钥正在创建")?;
            self.verify()?;
            directory
        };
        for name in ["zcode-official-auth.enc", "connection-vault.json"] {
            match fs::symlink_metadata(self.root.path.join(name)) {
                Err(error) if error.kind() == std::io::ErrorKind::NotFound => {}
                Err(error) => return Err(error.into()),
                Ok(_) => bail!("凭据主密钥缺失，已保留原资料"),
            }
        }
        if let Some(directory) = &self.directory {
            for entry in fs::read_dir(&directory.path)? {
                let entry = entry?;
                ensure!(
                    !matches!(
                        entry.path().extension().and_then(|v| v.to_str()),
                        Some("enc" | "vault")
                    ),
                    "凭据主密钥缺失，已保留原密文"
                );
            }
        } else {
            fs::DirBuilder::new()
                .mode(0o700)
                .create(self.root.path.join(".credential-vault"))?;
        }
        self.root.verify()?;
        let directory = Root::capture(&self.root.path.join(".credential-vault"), true)?;
        let mut temporary = NamedTempFile::new_in(&directory.path)?;
        let mut key = Zeroizing::new([0_u8; 32]);
        SystemRandom::new()
            .fill(key.as_mut())
            .map_err(|_| anyhow::anyhow!("无法生成凭据主密钥"))?;
        #[cfg(target_os = "linux")]
        {
            let id = secret_service::store(&self.root.path, &key)?;
            temporary.write_all(&id)?;
        }
        #[cfg(not(target_os = "linux"))]
        temporary.write_all(key.as_ref())?;
        temporary.as_file().sync_all()?;
        let expected = object(temporary.as_file())?;
        directory.verify()?;
        let published = temporary
            .persist_noclobber(directory.path.join(KEY_FILE))
            .map_err(|error| error.error)
            .context("凭据主密钥已存在或无法发布")?;
        directory.same_object(KEY_FILE, expected, 32)?;
        drop(published);
        directory.sync()?;
        self.root.sync()?;
        let current = Self::capture(&self.root)?;
        let published = current.key()?;
        ensure!(
            published.as_slice() == key.as_ref(),
            "凭据主密钥发布结果无法确认"
        );
        Ok(current)
    }

    pub(super) fn seal(
        &self,
        purpose: &str,
        plaintext: &[u8],
        create: bool,
    ) -> Result<(Vec<u8>, Self)> {
        ensure!(
            !plaintext.is_empty() && plaintext.len() <= LIMIT,
            "凭据明文大小无效"
        );
        let aad = aad(purpose)?;
        let current = self.with_key(create)?;
        let key = current.key()?;
        let key = LessSafeKey::new(
            UnboundKey::new(&AES_256_GCM, &key).map_err(|_| anyhow::anyhow!("凭据密钥无效"))?,
        );
        let mut nonce = [0_u8; 12];
        SystemRandom::new()
            .fill(&mut nonce)
            .map_err(|_| anyhow::anyhow!("无法生成凭据 nonce"))?;
        let mut body = Zeroizing::new(plaintext.to_vec());
        key.seal_in_place_append_tag(
            Nonce::assume_unique_for_key(nonce),
            Aad::from(aad.as_bytes()),
            &mut *body,
        )
        .map_err(|_| anyhow::anyhow!("凭据加密失败"))?;
        let mut encrypted = Vec::with_capacity(16 + body.len());
        encrypted.extend_from_slice(MAGIC);
        encrypted.extend_from_slice(&nonce);
        encrypted.extend_from_slice(&body);
        current.verify()?;
        Ok((encrypted, current))
    }

    pub(super) fn open(&self, purpose: &str, encrypted: &[u8]) -> Result<Zeroizing<Vec<u8>>> {
        ensure!(
            (32..=LIMIT + 32).contains(&encrypted.len()) && encrypted.starts_with(MAGIC),
            "凭据密文格式无法确认"
        );
        let aad = aad(purpose)?;
        let key = self.key()?;
        let key = LessSafeKey::new(
            UnboundKey::new(&AES_256_GCM, &key).map_err(|_| anyhow::anyhow!("凭据密钥无效"))?,
        );
        let nonce: [u8; 12] = encrypted[4..16].try_into()?;
        let mut body = Zeroizing::new(encrypted[16..].to_vec());
        let length = key
            .open_in_place(
                Nonce::assume_unique_for_key(nonce),
                Aad::from(aad.as_bytes()),
                &mut body,
            )
            .map_err(|_| anyhow::anyhow!("凭据密文无法核验"))?
            .len();
        body.truncate(length);
        self.verify()?;
        Ok(body)
    }
}

fn aad(purpose: &str) -> Result<String> {
    if purpose.is_empty()
        || purpose.len() > 128
        || !purpose
            .bytes()
            .all(|byte| byte.is_ascii_alphanumeric() || b"-_.".contains(&byte))
    {
        bail!("凭据用途无效")
    }
    Ok(format!("CMB1:{purpose}"))
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::os::unix::fs::{PermissionsExt, symlink};

    fn root() -> (tempfile::TempDir, Root) {
        let directory = tempfile::tempdir().unwrap();
        fs::set_permissions(directory.path(), fs::Permissions::from_mode(0o700)).unwrap();
        let root = Root::capture(directory.path(), false).unwrap();
        (directory, root)
    }

    #[test]
    #[cfg_attr(
        target_os = "linux",
        ignore = "requires an isolated Secret Service session"
    )]
    fn capture_is_passive_and_ciphertext_is_purpose_bound() -> Result<()> {
        let (directory, root) = root();
        let vault = Vault::capture(&root)?;
        assert_eq!(fs::read_dir(directory.path())?.count(), 0);
        let (mut ciphertext, bound) = vault.seal("zcode-official", b"synthetic plaintext", true)?;
        assert_eq!(
            bound.open("zcode-official", &ciphertext)?.as_slice(),
            b"synthetic plaintext"
        );
        assert!(bound.open("another-purpose", &ciphertext).is_err());
        assert!(!ciphertext.windows(19).any(|v| v == b"synthetic plaintext"));
        ciphertext[16] ^= 1;
        assert!(bound.open("zcode-official", &ciphertext).is_err());
        assert!(vault.verify().is_err());
        assert_eq!(
            fs::metadata(directory.path().join(".credential-vault"))?.mode() & 0o777,
            0o700
        );
        assert_eq!(
            fs::metadata(directory.path().join(".credential-vault").join(KEY_FILE))?.mode() & 0o777,
            0o600
        );
        Ok(())
    }

    #[test]
    #[cfg_attr(
        target_os = "linux",
        ignore = "requires an isolated Secret Service session"
    )]
    fn key_permissions_links_replacement_and_truncation_are_rejected() -> Result<()> {
        let (directory, root) = root();
        let (_, bound) = Vault::capture(&root)?.seal("zcode-official", b"synthetic", true)?;
        let key = directory.path().join(".credential-vault").join(KEY_FILE);
        let saved = directory.path().join("saved-key");
        fs::rename(&key, &saved)?;
        symlink(&saved, &key)?;
        assert!(Vault::capture(&root).is_err());
        fs::remove_file(&key)?;
        fs::hard_link(&saved, &key)?;
        assert!(Vault::capture(&root).is_err());
        fs::remove_file(&key)?;
        fs::rename(&saved, &key)?;
        fs::set_permissions(&key, fs::Permissions::from_mode(0o644))?;
        assert!(Vault::capture(&root).is_err());
        fs::set_permissions(&key, fs::Permissions::from_mode(0o600))?;
        fs::write(&key, [1_u8; 31])?;
        assert!(Vault::capture(&root).is_err());
        assert!(bound.verify().is_err());
        assert_eq!(fs::metadata(&key)?.len(), 31);
        Ok(())
    }

    #[test]
    fn a_missing_key_never_replaces_existing_encrypted_material() -> Result<()> {
        let (directory, root) = root();
        let ciphertext = directory.path().join("zcode-official-auth.enc");
        fs::write(&ciphertext, b"CMB1-synthetic-saved-ciphertext")?;
        let vault = Vault::capture(&root)?;
        assert!(vault.seal("zcode-official", b"new value", true).is_err());
        assert!(
            !directory
                .path()
                .join(".credential-vault")
                .join(KEY_FILE)
                .exists()
        );
        assert_eq!(fs::read(&ciphertext)?, b"CMB1-synthetic-saved-ciphertext");
        Ok(())
    }

    #[test]
    #[cfg(not(target_os = "linux"))]
    fn existing_node_vault_and_rust_exchange_current_cmb1_payloads() -> Result<()> {
        let (directory, root) = root();
        let (ciphertext, bound) =
            Vault::capture(&root)?.seal("zcode-official", b"rust synthetic", true)?;
        let module = Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("../../desktop/shared/private-credentials.cjs");
        let script = r#"const assert=require('node:assert/strict');
const {PrivateCredentials}=require(process.argv[1]);
(async()=>{const vault=new PrivateCredentials(process.argv[2],'zcode-official');
const opened=await vault.decryptStringAsync(Buffer.from(process.argv[3],'hex'));
assert.equal(opened.result,'rust synthetic');vault.assertCurrent(opened);
const output=await vault.encryptStringAsync('node synthetic');vault.assertCurrent(output);
process.stdout.write(output.toString('hex'));})().catch(e=>{console.error(e.message);process.exitCode=1;});"#;
        let output = std::process::Command::new("node")
            .arg("-e")
            .arg(script)
            .arg(module)
            .arg(directory.path())
            .arg(hex::encode(ciphertext))
            .output()?;
        ensure!(output.status.success(), "Node 容器互操作检查失败");
        let returned = hex::decode(output.stdout)?;
        assert_eq!(
            bound.open("zcode-official", &returned)?.as_slice(),
            b"node synthetic"
        );
        Ok(())
    }
}
