//! OHOS stores a small wrapping key in Asset Store; the multi-account vault is
//! an authenticated, atomically replaced private file. A failed write must fail
//! the cloud operation before it consumes refreshed credentials.
use anyhow::{Result, anyhow, ensure};
use chacha20poly1305::{XChaCha20Poly1305, XNonce, aead::{Aead, KeyInit}};
use std::{ffi::{CStr, CString, c_char, c_void}, fs::{self, OpenOptions}, io::{Read, Write}, path::PathBuf};
use zeroize::Zeroizing;
const MAGIC: &[u8] = b"CMBV1";
const LIMIT: u64 = 4 * 1024 * 1024;
struct VaultFile { path: PathBuf, key: Zeroizing<[u8; 32]> }
impl VaultFile {
    fn load(&self) -> Result<Zeroizing<Vec<u8>>> {
        let file = match fs::File::open(&self.path) {
            Ok(file) => file,
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(Zeroizing::new(Vec::new())),
            Err(e) => return Err(e.into()),
        };
        let mut raw = Vec::new(); file.take(LIMIT + 1).read_to_end(&mut raw)?;
        ensure!(raw.len() as u64 <= LIMIT && raw.len() >= MAGIC.len() + 24 + 16 && raw.starts_with(MAGIC), "Invalid cloud vault");
        let cipher = XChaCha20Poly1305::new_from_slice(self.key.as_ref()).map_err(|_| anyhow!("Invalid vault key"))?;
        let plain = cipher.decrypt(XNonce::from_slice(&raw[5..29]), &raw[29..]).map_err(|_| anyhow!("Cloud vault authentication failed"))?;
        Ok(Zeroizing::new(plain))
    }
    fn save(&self, plain: &[u8]) -> Result<()> {
        ensure!(plain.len() as u64 <= LIMIT - 64, "Cloud vault too large");
        let mut nonce = [0u8; 24]; getrandom::fill(&mut nonce).map_err(|_| anyhow!("Randomness unavailable"))?;
        let cipher = XChaCha20Poly1305::new_from_slice(self.key.as_ref()).map_err(|_| anyhow!("Invalid vault key"))?;
        let encrypted = cipher.encrypt(XNonce::from_slice(&nonce), plain).map_err(|_| anyhow!("Cloud vault encryption failed"))?;
        let temporary = self.path.with_extension(format!("{}.tmp", uuid::Uuid::new_v4()));
        let result = (|| -> Result<()> {
            let mut options = OpenOptions::new(); options.write(true).create_new(true);
            #[cfg(unix)] { use std::os::unix::fs::OpenOptionsExt; options.mode(0o600); }
            let mut file = options.open(&temporary)?;
            file.write_all(MAGIC)?; file.write_all(&nonce)?; file.write_all(&encrypted)?; file.sync_all()?;
            fs::rename(&temporary, &self.path)?;
            fs::File::open(self.path.parent().ok_or_else(|| anyhow!("Invalid vault path"))?)?.sync_all()?;
            Ok(())
        })();
        if result.is_err() { let _ = fs::remove_file(temporary); }
        result
    }
}
extern "C" fn persist(text: *const c_char, context: *mut c_void) -> i32 {
    if text.is_null() || context.is_null() { return 0; }
    let vault = unsafe { &*(context as *const VaultFile) };
    i32::from(vault.save(unsafe { CStr::from_ptr(text) }.to_bytes()).is_ok())
}
#[unsafe(no_mangle)]
pub unsafe extern "C" fn cmb_cloud_call_sealed(input: *const c_char, path: *const c_char, key: *const u8, key_len: usize) -> *mut c_char {
    let run = || -> Result<*mut c_char> {
        ensure!(!input.is_null() && !path.is_null() && !key.is_null() && key_len == 32, "Invalid native cloud request");
        let path = PathBuf::from(unsafe { CStr::from_ptr(path) }.to_str()?);
        ensure!(path.is_absolute(), "Cloud vault path must be private and absolute");
        let mut secret = Zeroizing::new([0u8; 32]); secret.copy_from_slice(unsafe { std::slice::from_raw_parts(key, key_len) });
        let mut vault = VaultFile { path, key: secret };
        let mut plain = vault.load()?; plain.push(0);
        Ok(unsafe { crate::cmb_cloud_call(input, plain.as_ptr().cast(), persist, (&mut vault as *mut VaultFile).cast()) })
    };
    match run() {
        Ok(value) => value,
        Err(_) => CString::new(r#"{"ok":false,"error":"Cloud login storage unavailable"}"#).unwrap().into_raw(),
    }
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn sealed_vault_roundtrip_corruption_and_wrong_key() {
        let dir = std::env::temp_dir().join(format!("cmb-vault-{}", uuid::Uuid::new_v4())); fs::create_dir(&dir).unwrap();
        let vault = VaultFile { path: dir.join("vault"), key: Zeroizing::new([7; 32]) };
        assert!(vault.load().unwrap().is_empty());
        vault.save(b"credentials that must never appear on disk").unwrap();
        let first = fs::read(&vault.path).unwrap();
        assert!(!first.windows(11).any(|w| w == b"credentials"));
        assert_eq!(&*vault.load().unwrap(), b"credentials that must never appear on disk");
        vault.save(b"refreshed").unwrap(); assert_ne!(fs::read(&vault.path).unwrap(), first);
        let wrong = VaultFile { path: vault.path.clone(), key: Zeroizing::new([8; 32]) }; assert!(wrong.load().is_err());
        let mut bad = fs::read(&vault.path).unwrap(); *bad.last_mut().unwrap() ^= 1; fs::write(&vault.path, bad).unwrap(); assert!(vault.load().is_err());
        assert_eq!(fs::read_dir(&dir).unwrap().count(), 1);
        fs::remove_dir_all(dir).unwrap();
    }
}
