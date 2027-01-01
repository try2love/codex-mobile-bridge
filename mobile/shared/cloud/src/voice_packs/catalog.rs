//! The only executable graphs we will load are pinned in the application.
//! The network and side-loaded paths publish exactly the same files.
use anyhow::{Result, ensure};
use serde::Deserialize;
use ring::digest;
use std::{
    collections::BTreeMap,
    fs::{self, File},
    io::{self, Read, Seek, SeekFrom, Write},
    path::Path,
    sync::{LazyLock, atomic::{AtomicUsize, Ordering}},
};

#[derive(Deserialize)]
struct Asset {
    size: usize,
    sha256: String,
    #[serde(default)]
    url: String,
}

#[derive(Deserialize)]
pub(super) struct Base {
    sources: Vec<Asset>,
    files: BTreeMap<String, Asset>,
}

pub(super) static BASES: LazyLock<BTreeMap<String, Base>> =
    LazyLock::new(|| serde_json::from_str(include_str!("../../voice/catalog.json")).expect("embedded catalog"));

pub(super) static DOWNLOADED: AtomicUsize = AtomicUsize::new(0);

fn allowed(url: &url::Url) -> bool {
    url.scheme() == "https" && url.port().is_none() && url.username().is_empty()
        && url.password().is_none()
        && matches!(url.host_str(), Some("github.com" | "release-assets.githubusercontent.com" | "objects.githubusercontent.com"))
}

pub(super) fn size(path: &Path) -> Option<usize> {
    fs::symlink_metadata(path).ok().filter(|m| m.is_file()).map(|m| m.len() as usize)
}

fn hash(file: &mut impl Read) -> Result<String> {
    let mut sha = digest::Context::new(&digest::SHA256);
    let mut buffer = vec![0; 64 * 1024];
    loop {
        let n = match file.read(&mut buffer) {
            Err(e) if e.kind() == io::ErrorKind::Interrupted => continue,
            result => result?,
        };
        if n == 0 { break; }
        sha.update(&buffer[..n]);
    }
    Ok(sha.finish().as_ref().iter().map(|b| format!("{b:02x}")).collect())
}

impl Asset {
    fn verify(&self, path: &Path) -> Result<()> {
        ensure!(size(path) == Some(self.size) && hash(&mut File::open(path)?)? == self.sha256);
        Ok(())
    }
}

impl Base {
    pub(super) fn single_source(&self) -> Option<&str> {
        match self.sources.as_slice() {
            [asset] => Some(&asset.url),
            _ => None,
        }
    }

    pub(super) fn bytes(&self) -> usize {
        self.sources.iter().map(|s| s.size).sum()
    }

    pub(super) fn matches_size(&self, size: usize) -> bool {
        let overhead = if self.sources.len() == 1 { 0 } else { 4096 };
        (self.bytes()..=self.bytes() + overhead).contains(&size)
    }

    pub(super) fn storage(&self) -> usize {
        self.files.values().map(|s| s.size).sum()
    }

    pub(super) fn ready(&self, root: &Path) -> bool {
        self.files.iter().all(|(name, asset)| size(&root.join(name)) == Some(asset.size))
    }

    pub(super) fn verify(&self, root: &Path) -> Result<()> {
        for (name, asset) in &self.files {
            asset.verify(&root.join(name))?;
        }
        Ok(())
    }

    // Never unpack an archive path. Skip examples, links and unused language resources.
    fn extract(&self, archive: &Path, dest: &Path) -> Result<()> {
        self.sources[0].verify(archive)?;
        let stream = bzip2::read::BzDecoder::new(io::BufReader::new(File::open(archive)?));
        let mut tar = tar::Archive::new(stream.take(384 * 1024 * 1024));
        for entry in tar.entries()? {
            let mut file = entry?;
            if !file.header().entry_type().is_file() {
                continue;
            }
            let path = file.path()?;
            let Some(name) = path.file_name().and_then(|s| s.to_str()) else { continue };
            let Some(asset) = self.files.get(name) else { continue };
            ensure!(file.size() == asset.size as u64);
            let dest = dest.join(name);
            let mut out = File::create_new(dest)?;
            io::copy(&mut file, &mut out)?;
            out.flush()?;
        }
        Ok(())
    }

    pub(super) fn install(&self, dest: &Path, stage: &Path, local: Option<&Path>) -> Result<()> {
        fs::create_dir(stage)?;
        if let Some(input) = local {
            // A single publisher archive, or a stored ZIP containing the original
            // release files when a base also requires a vocoder and dictionary.
            if self.sources.len() == 1 {
                self.extract(input, stage)?;
            } else {
                // This format is a small directory of known, stored files. Check
                // the footer before opening an untrusted, potentially huge index.
                let mut source = File::open(input)?;
                let length = source.metadata()?.len();
                ensure!((self.bytes() as u64..=self.bytes() as u64 + 4096).contains(&length));
                let mut tail = [0u8; 22];
                source.seek(SeekFrom::End(-22))?;
                source.read_exact(&mut tail)?;
                let count = self.sources.len() as u16;
                let index = u32::from_le_bytes(tail[16..20].try_into()?) as u64;
                let bytes = u32::from_le_bytes(tail[12..16].try_into()?) as u64;
                ensure!(&tail[..8] == b"PK\x05\x06\0\0\0\0"
                    && tail[8..10] == count.to_le_bytes() && tail[10..12] == count.to_le_bytes()
                    && tail[20..22] == [0,0] && bytes <= 4096 && index + bytes + 22 == length);
                source.rewind()?;
                let mut zip = zip::ZipArchive::new(source)?;
                ensure!(zip.len() == self.sources.len());
                for (i, asset) in self.sources.iter().enumerate() {
                    let name = asset.url.rsplit('/').next().unwrap();
                    let entry = zip.by_name(name)?;
                    ensure!(entry.size() == asset.size as u64 && entry.is_file()
                            && entry.compression() == zip::CompressionMethod::Stored);
                    let path = stage.join(name);
                    io::copy(&mut entry.take(asset.size as u64 + 1), &mut File::create_new(&path)?)?;
                    if i == 0 {
                        self.extract(&path, stage)?;
                        fs::remove_file(path)?;
                    }
                }
            }
        } else {
            let runtime = tokio::runtime::Builder::new_current_thread().enable_all().build()?;
            let mut before = 0;
            for (i, asset) in self.sources.iter().enumerate() {
                let path = stage.join(asset.url.rsplit('/').next().unwrap());
                runtime.block_on(crate::voice_download::fetch(&path, &asset.url, asset.size, &asset.sha256, allowed,
                    |received| DOWNLOADED.store(before + received, Ordering::Relaxed)))?;
                before += asset.size;
                if i == 0 {
                    self.extract(&path, stage)?;
                    fs::remove_file(path)?;
                }
            }
        }
        self.verify(stage)?;
        // An installation of this exact pinned graph is immutable. Never
        // remove one that could still be serving the current sentence.
        if dest.exists() {
            if self.verify(dest).is_ok() { return Ok(()); }
            let old = dest.with_extension("damaged");
            if old.exists() { fs::remove_dir_all(&old)?; }
            fs::rename(dest,&old)?;
            if let Err(error) = fs::rename(stage,dest) {
                fs::rename(&old,dest)?;
                return Err(error.into());
            }
            let _ = fs::remove_dir_all(old);
        } else {
            fs::rename(stage, dest)?;
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn reads_every_byte_in_a_partial_final_block() {
        use sha2::{Digest, Sha256};
        let bytes = vec![47; 65537];
        assert_eq!(hash(&mut bytes.as_slice()).unwrap(), format!("{:x}", Sha256::digest(&bytes)));
    }

    #[test]
    fn pinned_sources_and_redirects_only() {
        for base in BASES.values() {
            for asset in &base.sources {
                assert!(allowed(&asset.url.parse().unwrap()));
                assert!(asset.url.starts_with("https://github.com/k2-fsa/sherpa-onnx/releases/download/"));
                assert_eq!(asset.sha256.len(),64);
            }
        }
        for url in ["https://github.com.example.org", "https://x@github.com", "http://github.com",
                    "https://localhost", "https://github.com:444"] {
            assert!(!allowed(&url.parse().unwrap()));
        }
    }
}
