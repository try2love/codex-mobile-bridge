use super::service;
use anyhow::{Context, Result, ensure};
use std::{io, path::Path, ptr, slice};
use windows_sys::Win32::{
    Foundation::ERROR_NOT_FOUND,
    Security::Credentials::{
        CRED_PERSIST_LOCAL_MACHINE, CRED_TYPE_GENERIC, CREDENTIALW, CredFree, CredReadW, CredWriteW,
    },
};
use zeroize::Zeroizing;

struct Stored(*mut CREDENTIALW);

impl Drop for Stored {
    fn drop(&mut self) {
        // SAFETY: CredReadW returns one owned allocation, released exactly once.
        unsafe { CredFree(self.0.cast()) }
    }
}

impl Stored {
    fn find(root: &Path, id: &str) -> Result<Self> {
        let name = service(root)?;
        let expected: Vec<_> = id.encode_utf16().chain([0]).collect();
        // The default slot holds the most recently saved account. Other accounts
        // use the original Windows keyring's scoped target name.
        for target in [name.clone(), format!("{id}@{name}")] {
            let target: Vec<_> = target.encode_utf16().chain([0]).collect();
            let mut raw = ptr::null_mut();
            // SAFETY: target is NUL terminated, raw receives the native allocation.
            if unsafe { CredReadW(target.as_ptr(), CRED_TYPE_GENERIC, 0, &mut raw) } == 0 {
                let error = io::Error::last_os_error();
                if error.raw_os_error() == Some(ERROR_NOT_FOUND as i32) {
                    continue;
                }
                return Err(error.into());
            }
            ensure!(!raw.is_null());
            let stored = Self(raw);
            // SAFETY: UserName is a NUL-terminated string owned by stored. Comparing
            // sequentially stops at its first NUL, including for a shorter name.
            let user = unsafe { (*raw).UserName };
            if !user.is_null()
                && expected
                    .iter()
                    .enumerate()
                    .all(|(i, ch)| unsafe { *user.add(i) == *ch })
            {
                return Ok(stored);
            }
        }
        Err(io::Error::from_raw_os_error(ERROR_NOT_FOUND as i32))
            .context("未找到此云账号的系统凭据")
    }

    fn value(&self) -> Result<Zeroizing<String>> {
        // SAFETY: both the record and its blob remain owned by self.
        let item = unsafe { &*self.0 };
        let size = item.CredentialBlobSize as usize;
        ensure!(!item.CredentialBlob.is_null() && (2..=2560).contains(&size));
        let bytes = unsafe { slice::from_raw_parts(item.CredentialBlob, size) };
        if !bytes.contains(&0) {
            return Ok(Zeroizing::new(std::str::from_utf8(bytes)?.to_owned()));
        }
        let (pairs, remainder) = bytes.as_chunks::<2>();
        ensure!(remainder.is_empty());
        let text = Zeroizing::new(
            pairs
                .iter()
                .copied()
                .map(u16::from_le_bytes)
                .collect::<Vec<_>>(),
        );
        Ok(Zeroizing::new(String::from_utf16(&text)?))
    }
}

pub(super) fn read(root: &Path, id: &str) -> Result<Zeroizing<String>> {
    Stored::find(root, id)?.value()
}
pub(super) fn read_optional(root: &Path, id: &str) -> Result<Option<Zeroizing<String>>> {
    match read(root, id) {
        Ok(value) => Ok(Some(value)),
        Err(error)
            if error
                .root_cause()
                .downcast_ref::<io::Error>()
                .is_some_and(|error| error.raw_os_error() == Some(ERROR_NOT_FOUND as i32)) =>
        {
            Ok(None)
        }
        Err(error) => Err(error),
    }
}
pub(super) fn write(root: &Path, id: &str, previous: Option<&str>, next: &str) -> Result<()> {
    if let Some(previous) = previous {
        return replace(root, id, previous, next);
    }
    ensure!(read_optional(root, id)?.is_none(), "云账号凭据已变化");
    let mut target: Vec<_> = format!("{id}@{}", service(root)?)
        .encode_utf16()
        .chain([0])
        .collect();
    let mut user: Vec<_> = id.encode_utf16().chain([0]).collect();
    let mut bytes = Zeroizing::new(next.as_bytes().to_vec());
    ensure!(
        !bytes.is_empty() && bytes.len() <= 2560,
        "云账号凭据超过系统上限"
    );
    let record = CREDENTIALW {
        Type: CRED_TYPE_GENERIC,
        TargetName: target.as_mut_ptr(),
        CredentialBlobSize: bytes.len() as u32,
        CredentialBlob: bytes.as_mut_ptr(),
        Persist: CRED_PERSIST_LOCAL_MACHINE,
        UserName: user.as_mut_ptr(),
        ..unsafe { std::mem::zeroed() }
    };
    // SAFETY: buffers remain alive until CredWriteW has copied the record.
    ensure!(unsafe { CredWriteW(&record, 0) } != 0, "无法保存云账号凭据");
    ensure!(read(root, id)?.as_str() == next, "云账号凭据回读未确认");
    Ok(())
}

pub(super) fn replace(root: &Path, id: &str, previous: &str, next: &str) -> Result<()> {
    let stored = Stored::find(root, id)?;
    ensure!(stored.value()?.as_str() == previous, "云账号凭据已变化");
    let mut value = Zeroizing::new(next.as_bytes().to_vec());
    ensure!(
        !value.is_empty() && value.len() <= 2560,
        "云账号凭据超过系统上限"
    );
    // SAFETY: only the blob is replaced in this copy. stored owns all other fields
    // and both buffers live until CredWriteW has copied the record.
    let mut record = unsafe { *stored.0 };
    record.CredentialBlob = value.as_mut_ptr().cast();
    record.CredentialBlobSize = value.len() as u32;
    if unsafe { CredWriteW(&record, 0) } == 0 {
        return Err(io::Error::last_os_error()).context("无法保存云账号登录续期");
    }
    ensure!(read(root, id)?.as_str() == next, "云账号登录续期未确认");
    Ok(())
}
