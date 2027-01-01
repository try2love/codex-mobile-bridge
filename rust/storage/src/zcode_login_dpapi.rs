use anyhow::{Result, bail, ensure};
use std::{ptr, slice};
use windows_sys::Win32::{
    Foundation::LocalFree,
    Security::Cryptography::{
        CRYPT_INTEGER_BLOB, CRYPTPROTECT_UI_FORBIDDEN, CryptProtectData, CryptUnprotectData,
    },
};
use zeroize::Zeroizing;

const FORMAT: &[u8; 8] = b"CMBZDP1\0";
const PURPOSE_ENTROPY: &[u8] = b"org.codexmobilebridge:zcode-official-login:dpapi:v1";
const MAX_PLAINTEXT_BYTES: usize = 64 * 1024;

struct LocalBlob(CRYPT_INTEGER_BLOB);

impl Drop for LocalBlob {
    fn drop(&mut self) {
        if !self.0.pbData.is_null() {
            unsafe {
                ptr::write_bytes(self.0.pbData, 0, self.0.cbData as usize);
                LocalFree(self.0.pbData.cast());
            }
        }
    }
}

fn borrowed_blob(value: &[u8], max_bytes: usize) -> Result<CRYPT_INTEGER_BLOB> {
    ensure!(
        !value.is_empty() && value.len() <= max_bytes,
        "Windows private data size is invalid"
    );
    let cb_data = u32::try_from(value.len())?;
    Ok(CRYPT_INTEGER_BLOB {
        cbData: cb_data,
        pbData: value.as_ptr().cast_mut(),
    })
}

pub(crate) fn protect_private_data(
    plaintext: &[u8],
    entropy: &[u8],
    limit: usize,
) -> Result<Vec<u8>> {
    let input = borrowed_blob(plaintext, limit)?;
    let entropy = borrowed_blob(entropy, MAX_PLAINTEXT_BYTES)?;
    let mut output = LocalBlob(CRYPT_INTEGER_BLOB::default());
    let succeeded = unsafe {
        CryptProtectData(
            &input,
            ptr::null(),
            &entropy,
            ptr::null(),
            ptr::null(),
            CRYPTPROTECT_UI_FORBIDDEN,
            &mut output.0,
        )
    };
    ensure!(
        succeeded != 0,
        "Windows current-user DPAPI protection failed"
    );
    ensure!(
        !output.0.pbData.is_null()
            && output.0.cbData > 0
            && output.0.cbData as usize <= limit + 4096,
        "Windows current-user DPAPI returned an invalid credential"
    );

    let protected = unsafe { slice::from_raw_parts(output.0.pbData, output.0.cbData as usize) };
    Ok(protected.to_vec())
}

fn protect_with_entropy(plaintext: &[u8], entropy: &[u8]) -> Result<Vec<u8>> {
    let protected = protect_private_data(plaintext, entropy, MAX_PLAINTEXT_BYTES)?;
    let mut ciphertext = Vec::with_capacity(FORMAT.len() + protected.len());
    ciphertext.extend_from_slice(FORMAT);
    ciphertext.extend_from_slice(&protected);
    Ok(ciphertext)
}

pub(crate) fn unprotect_private_data(
    ciphertext: &[u8],
    entropy: &[u8],
    limit: usize,
) -> Result<Zeroizing<Vec<u8>>> {
    let input = borrowed_blob(ciphertext, limit + 4096)?;
    let entropy = borrowed_blob(entropy, MAX_PLAINTEXT_BYTES)?;
    let mut output = LocalBlob(CRYPT_INTEGER_BLOB::default());
    let succeeded = unsafe {
        CryptUnprotectData(
            &input,
            ptr::null_mut(),
            &entropy,
            ptr::null(),
            ptr::null(),
            CRYPTPROTECT_UI_FORBIDDEN,
            &mut output.0,
        )
    };
    if succeeded == 0 {
        bail!("Windows current-user DPAPI credential could not be unprotected");
    }
    ensure!(
        !output.0.pbData.is_null() && output.0.cbData > 0 && output.0.cbData as usize <= limit,
        "Windows current-user DPAPI returned an invalid credential"
    );

    let plaintext = unsafe { slice::from_raw_parts(output.0.pbData, output.0.cbData as usize) };
    Ok(Zeroizing::new(plaintext.to_vec()))
}

fn unprotect_with_entropy(ciphertext: &[u8], entropy: &[u8]) -> Result<Zeroizing<Vec<u8>>> {
    unprotect_private_data(ciphertext, entropy, MAX_PLAINTEXT_BYTES)
}

pub fn protect_zcode_login(plaintext: &[u8]) -> Result<Vec<u8>> {
    protect_with_entropy(plaintext, PURPOSE_ENTROPY)
}

pub fn unprotect_zcode_login(ciphertext: &[u8]) -> Result<Zeroizing<Vec<u8>>> {
    ensure!(
        ciphertext.starts_with(FORMAT),
        "ZCode login credential format is unsupported"
    );
    unprotect_with_entropy(&ciphertext[FORMAT.len()..], PURPOSE_ENTROPY)
}

#[cfg(test)]
mod tests {
    use super::{
        PURPOSE_ENTROPY, protect_with_entropy, protect_zcode_login, unprotect_with_entropy,
        unprotect_zcode_login,
    };
    use zeroize::{Zeroize, Zeroizing};

    #[test]
    fn zcode_login_dpapi_round_trip_uses_current_user_protection() {
        let secret = Zeroizing::new(b"synthetic-zcode-login-secret".to_vec());
        let mut ciphertext = protect_zcode_login(&secret).expect("synthetic secret should encrypt");

        assert!(
            !ciphertext
                .windows(secret.len())
                .any(|window| window == secret.as_slice())
        );
        let plaintext = unprotect_zcode_login(&ciphertext).expect("same user should decrypt");
        assert_eq!(plaintext.as_slice(), secret.as_slice());

        ciphertext.zeroize();
    }

    #[test]
    fn zcode_login_dpapi_rejects_wrong_purpose_entropy() {
        let secret = Zeroizing::new(b"synthetic-zcode-login-secret".to_vec());
        let mut ciphertext = protect_with_entropy(&secret, b"wrong-purpose-entropy")
            .expect("synthetic secret should encrypt");

        assert!(unprotect_with_entropy(&ciphertext, PURPOSE_ENTROPY).is_err());

        ciphertext.zeroize();
    }
}
