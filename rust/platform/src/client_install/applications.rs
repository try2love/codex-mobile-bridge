use super::{has_reparse_component, safe_directory_under, safe_file_under, safe_root};
use crate::{antigravity::CliVersion, opened_file_path};
use serde::Deserialize;
use sha2::{Digest, Sha512};
use std::{
    collections::BTreeSet,
    fs::{self, File},
    io::{self, Read, Seek, SeekFrom},
    os::windows::{ffi::OsStrExt, fs::OpenOptionsExt, io::AsRawHandle},
    path::{Component, Path, PathBuf, Prefix},
    ptr,
    sync::Mutex,
    time::UNIX_EPOCH,
};
use windows_sys::Win32::Storage::FileSystem::{
    BY_HANDLE_FILE_INFORMATION, FILE_BASIC_INFO, FILE_FLAG_OPEN_REPARSE_POINT, FILE_SHARE_READ,
    FileBasicInfo, GetDriveTypeW, GetFileInformationByHandle, GetFileInformationByHandleEx,
    GetFileVersionInfoSizeW, GetFileVersionInfoW, VS_FIXEDFILEINFO, VerQueryValueW,
};

const MAX_MANIFEST: u64 = 1024 * 1024;
const MAX_HEADER: u64 = 16 * MAX_MANIFEST;

/// Installation metadata is only suitable for display, never for launching a program.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum DefaultApplication {
    Codex,
    Claude,
    Deepseek,
    AntigravityApp,
    AntigravityIde,
    AntigravityCli,
    Zcode,
}

pub(super) fn discover_antigravity(roots: &[PathBuf], home: Option<&Path>) -> BTreeSet<PathBuf> {
    let mut candidates = BTreeSet::new();
    for root in roots {
        for name in ["Antigravity", "Antigravity IDE", "Antigravity-IDE"] {
            let Ok(Some(folder)) = safe_directory_under(root, Path::new(name)) else {
                continue;
            };
            let executable = format!("{name}.exe");
            candidates.insert(folder.join(&executable));
            if let Ok(children) = fs::read_dir(&folder) {
                for entry in children.flatten().take(256) {
                    if entry.file_name().to_string_lossy().starts_with("app-") {
                        candidates.insert(entry.path().join(&executable));
                    }
                }
            }
        }
    }
    if let Some(home) = home {
        candidates.insert(home.join(".gemini/bin/agy.exe"));
        candidates.insert(home.join(".antigravity/antigravity/bin/agy.exe"));
    }
    candidates
        .into_iter()
        .filter_map(|path| {
            let (_, canonical) = identify_default_application(&path)?;
            Some(canonical)
        })
        .collect()
}

/// Reject alternate streams, mapped network drives and device paths before opening a file.
pub fn local_application_path(path: &Path) -> bool {
    let Some(raw) = path.to_str() else {
        return false;
    };
    let Some(Component::Prefix(prefix)) = path.components().next() else {
        return false;
    };
    let Prefix::Disk(letter) = prefix.kind() else {
        return false;
    };
    if !path.is_absolute()
        || raw.trim() != raw
        || raw.encode_utf16().count() > 32767
        || raw.chars().any(char::is_control)
        || raw[2..].contains(':')
        || raw
            .split(['/', '\\'])
            .any(|part| matches!(part, "." | ".."))
    {
        return false;
    }
    let drive = [letter as u16, b':' as u16, b'\\' as u16, 0];
    // DRIVE_REMOVABLE or DRIVE_FIXED.
    matches!(unsafe { GetDriveTypeW(drive.as_ptr()) }, 2 | 3)
}

fn desktop_package(root: &Path, image: &Path, application: DefaultApplication) -> Option<()> {
    use super::msix;
    let _bundle = open_member(root, "resources/app.asar")
        .or_else(|| open_member(root, "resources/app/package.json"))?;
    if !has_product_version(image) {
        return None;
    }
    // Packaged desktop clients must be the GUI of a current user registration.
    for ancestor in root.ancestors() {
        if !ancestor.join("AppxManifest.xml").try_exists().ok()? {
            continue;
        }
        let (family, names): (_, &[&str]) = match application {
            DefaultApplication::Codex => (msix::CODEX, msix::CODEX_GUI),
            DefaultApplication::Claude => (msix::CLAUDE, &["Claude.exe"]),
            _ => return None,
        };
        return msix::roots(family)
            .ok()?
            .iter()
            .any(|package| msix::gui(package, names).ok().flatten().as_deref() == Some(image))
            .then_some(());
    }
    Some(())
}

pub fn identify_default_application(path: &Path) -> Option<(DefaultApplication, PathBuf)> {
    // Scans supply canonical paths. Manual choices have to pass the ordinary
    // drive-letter check on their original spelling as well.
    let raw = path.to_str()?;
    let ordinary = raw.strip_prefix(r"\\?\").unwrap_or(raw);
    if !local_application_path(Path::new(ordinary)) {
        return None;
    }
    let name = path.file_name()?.to_str()?.to_ascii_lowercase();
    let root = safe_root(path.parent()?).ok()??;
    let mut file = open_member(&root, path.file_name()?.to_str()?)?;
    let canonical = opened_file_path(&file).ok()?;
    let application = match name.as_str() {
        "codex.exe" | "chatgpt.exe" => DefaultApplication::Codex,
        "claude.exe" | "claude desktop.exe" => DefaultApplication::Claude,
        "dsh desktop.exe"
        | "deepseek harness.exe"
        | "deepseekharness.exe"
        | "deepseek-harness.exe" => DefaultApplication::Deepseek,
        "agy.exe" => {
            verify_cli(&root, &mut file)?;
            DefaultApplication::AntigravityCli
        }
        "zcode.exe" => {
            open_member(&root, "resources/app.asar")?;
            if !has_product_version(&canonical) {
                return None;
            }
            DefaultApplication::Zcode
        }
        "antigravity.exe" | "antigravity ide.exe" | "antigravity-ide.exe" => identify_gui(&root)?,
        _ => return None,
    };
    if matches!(
        application,
        DefaultApplication::Codex | DefaultApplication::Claude | DefaultApplication::Deepseek
    ) {
        desktop_package(&root, &canonical, application)?;
    }
    if opened_file_path(&file).ok()? != canonical || has_reparse_component(path).ok()? {
        return None;
    }
    Some((application, canonical))
}

fn open_member(root: &Path, relative: &str) -> Option<File> {
    let path = safe_file_under(root, relative.into()).ok()??;
    // Keep update/rename operations out while reading the paired metadata and binary.
    let file = File::options()
        .read(true)
        .share_mode(FILE_SHARE_READ)
        .custom_flags(FILE_FLAG_OPEN_REPARSE_POINT)
        .open(&path)
        .ok()?;
    if !file.metadata().ok()?.is_file()
        || opened_file_path(&file).ok()? != path
        || has_reparse_component(&path).ok()?
    {
        return None;
    }
    Some(file)
}

fn manifest<T: for<'de> Deserialize<'de>>(mut file: &File) -> Option<T> {
    if !(1..=MAX_MANIFEST).contains(&file.metadata().ok()?.len()) {
        return None;
    }
    let mut bytes = Vec::new();
    file.read_to_end(&mut bytes).ok()?;
    serde_json::from_slice(&bytes).ok()
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct Product {
    application_name: Option<String>,
    name: Option<String>,
    product_name: Option<String>,
}

fn identify_gui(root: &Path) -> Option<DefaultApplication> {
    if let Some(file) = open_member(root, "resources/app/product.json") {
        let product: Product = manifest(&file)?;
        match product.application_name.as_deref() {
            Some("antigravity") => return Some(DefaultApplication::AntigravityApp),
            Some("antigravity-ide") => return Some(DefaultApplication::AntigravityIde),
            _ => (),
        }
    }
    let package = asar_package(open_member(root, "resources/app.asar")?)?;
    let name = package.name.as_deref().unwrap_or_default();
    let title = package
        .product_name
        .unwrap_or_default()
        .to_ascii_lowercase();
    if name == "antigravity-ide" || title == "antigravity ide" {
        Some(DefaultApplication::AntigravityIde)
    } else if name == "antigravity" || title == "antigravity" {
        Some(DefaultApplication::AntigravityApp)
    } else {
        None
    }
}

#[derive(Deserialize)]
struct AsarIndex {
    files: AsarFiles,
}

#[derive(Deserialize)]
struct AsarFiles {
    #[serde(rename = "package.json")]
    package: AsarEntry,
}

#[derive(Deserialize)]
struct AsarEntry {
    offset: String,
    size: u64,
    #[serde(default)]
    unpacked: bool,
}

fn asar_package(mut file: File) -> Option<Product> {
    let mut header = [0; 16];
    file.read_exact(&mut header).ok()?;
    let size = u64::from(u32::from_le_bytes(header[4..8].try_into().ok()?));
    let length = u64::from(u32::from_le_bytes(header[12..16].try_into().ok()?));
    if !(1..=MAX_HEADER).contains(&length) || !(length + 8..=MAX_HEADER + 12).contains(&size) {
        return None;
    }
    let mut index = vec![0; length as usize];
    file.read_exact(&mut index).ok()?;
    let entry = serde_json::from_slice::<AsarIndex>(&index)
        .ok()?
        .files
        .package;
    let start = (8 + size).checked_add(entry.offset.parse().ok()?)?;
    if entry.unpacked
        || !(1..MAX_MANIFEST).contains(&entry.size)
        || start.checked_add(entry.size)? > file.metadata().ok()?.len()
    {
        return None;
    }
    file.seek(SeekFrom::Start(start)).ok()?;
    serde_json::from_reader(file.take(entry.size)).ok()
}

#[derive(Clone, Copy, PartialEq, Eq)]
struct FileStamp {
    volume: u32,
    index: u64,
    change_time: i64,
    modified: i64,
    size: u64,
}

fn stamp(file: &File) -> Option<FileStamp> {
    let mut info = BY_HANDLE_FILE_INFORMATION::default();
    let mut basic = FILE_BASIC_INFO::default();
    // SAFETY: The owned handle and both correctly sized output buffers outlive both calls.
    unsafe {
        if GetFileInformationByHandle(file.as_raw_handle(), &mut info) == 0
            || GetFileInformationByHandleEx(
                file.as_raw_handle(),
                FileBasicInfo,
                ptr::from_mut(&mut basic).cast(),
                size_of::<FILE_BASIC_INFO>() as u32,
            ) == 0
        {
            return None;
        }
    }
    Some(FileStamp {
        volume: info.dwVolumeSerialNumber,
        index: (u64::from(info.nFileIndexHigh) << 32) | u64::from(info.nFileIndexLow),
        change_time: basic.ChangeTime,
        modified: basic.LastWriteTime,
        size: (u64::from(info.nFileSizeHigh) << 32) | u64::from(info.nFileSizeLow),
    })
}

fn verify_cli(root: &Path, executable: &mut File) -> Option<()> {
    static VERIFIED: Mutex<Vec<(FileStamp, String)>> = Mutex::new(Vec::new());
    let metadata = open_member(root, "agy.version.json")?;
    let version: CliVersion = manifest(&metadata)?;
    let identity = stamp(executable)?;
    let mtime = executable
        .metadata()
        .ok()?
        .modified()
        .ok()?
        .duration_since(UNIX_EPOCH)
        .ok()?;
    let expected = version.expected_digest(identity.size, identity.index, mtime)?;
    let cacheable = identity.change_time != 0 && identity.index != 0;
    if cacheable
        && VERIFIED
            .lock()
            .ok()?
            .iter()
            .any(|(entry, hash)| *entry == identity && hash == &expected)
    {
        return Some(());
    }
    let mut digest = Sha512::new();
    if io::copy(executable, &mut digest).ok()? != identity.size
        || format!("{:x}", digest.finalize()) != expected
        || stamp(executable)? != identity
    {
        return None;
    }
    if cacheable {
        let mut cache = VERIFIED.lock().ok()?;
        if cache.len() == 16 {
            cache.remove(0);
        }
        cache.push((identity, expected));
    }
    Some(())
}

fn has_product_version(path: &Path) -> bool {
    let path: Vec<_> = path.as_os_str().encode_wide().chain([0]).collect();
    // SAFETY: The path and query are NUL-terminated. VerQueryValue returns a pointer
    // inside the live version buffer. Verify the reported size before reading it.
    unsafe {
        let size = GetFileVersionInfoSizeW(path.as_ptr(), ptr::null_mut());
        if !(1..=MAX_MANIFEST as u32).contains(&size) {
            return false;
        }
        let mut buffer = vec![0u8; size as usize];
        if GetFileVersionInfoW(path.as_ptr(), 0, size, buffer.as_mut_ptr().cast()) == 0 {
            return false;
        }
        let mut version = ptr::null_mut();
        let mut length = 0;
        VerQueryValueW(
            buffer.as_ptr().cast(),
            windows_sys::w!("\\"),
            &mut version,
            &mut length,
        ) != 0
            && !version.is_null()
            && length as usize >= size_of::<VS_FIXEDFILEINFO>()
            && version
                .cast::<VS_FIXEDFILEINFO>()
                .read_unaligned()
                .dwSignature
                == 0xfeef04bd
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::antigravity::CLI_RELEASES;
    use serde_json::json;
    use std::os::windows::fs::symlink_dir;

    fn package(name: &str, offset: &str, unpacked: bool) -> Vec<u8> {
        let bytes = json!({"name":name,"version":"1.0"}).to_string();
        let index = json!({"files":{"package.json":{
            "size":bytes.len(),"offset":offset,"unpacked":unpacked
        }}})
        .to_string();
        let len = index.len() as u32;
        let mut data: Vec<u8> = [4, len + 8, len + 4, len]
            .into_iter()
            .flat_map(u32::to_le_bytes)
            .collect();
        data.extend(index.bytes());
        data.extend(bytes.bytes());
        data
    }

    #[test]
    fn finds_verified_windows_app_and_versioned_ide_without_trusting_names() -> io::Result<()> {
        let fixture = tempfile::tempdir()?;
        let root = fixture.path().canonicalize()?;
        let app = root.join("Antigravity/Antigravity.exe");
        let ide = root.join("Antigravity IDE/app-2.6/Antigravity IDE.exe");
        for file in [&app, &ide] {
            fs::create_dir_all(file.parent().unwrap().join("resources/app"))?;
            fs::write(file, b"application fixture")?;
        }
        let product = app.parent().unwrap().join("resources/app/product.json");
        fs::write(&product, br#"{"applicationName":"other"}"#)?;
        assert!(identify_default_application(&app).is_none());
        fs::write(&product, br#"{"applicationName":"antigravity"}"#)?;
        let archive = ide.parent().unwrap().join("resources/app.asar");
        for value in [
            package("other", "0", false),
            package("antigravity-ide", "0", true),
            package("antigravity-ide", "18446744073709551615", false),
            vec![255; 16],
        ] {
            fs::write(&archive, value)?;
            assert!(identify_default_application(&ide).is_none());
        }
        fs::write(&archive, package("antigravity-ide", "0", false))?;
        assert_eq!(
            identify_default_application(&app),
            Some((DefaultApplication::AntigravityApp, app.clone()))
        );
        assert_eq!(
            identify_default_application(&ide),
            Some((DefaultApplication::AntigravityIde, ide.clone()))
        );
        symlink_dir(app.parent().unwrap(), root.join("alias"))?;
        assert!(identify_default_application(&root.join("alias/Antigravity.exe")).is_none());
        assert!(
            identify_default_application(Path::new(r"\\server\share\Antigravity.exe")).is_none()
        );
        assert_eq!(
            discover_antigravity(&[root], None),
            BTreeSet::from([app, ide])
        );
        Ok(())
    }

    #[test]
    fn cli_requires_matching_release_metadata_and_rechecks_after_same_size_changes()
    -> io::Result<()> {
        let home = tempfile::tempdir()?;
        let bin = home.path().join(".gemini/bin");
        fs::create_dir_all(&bin)?;
        let exe = bin.join("agy.exe");
        let version = bin.join("agy.version.json");
        fs::write(&exe, b"good")?;
        let mtime = exe.metadata()?.modified()?;
        let valid = json!({"schemaVersion":1,"releaseBaseUrl":CLI_RELEASES[1],
            "size":4,"ino":0,"mtimeMs":mtime.duration_since(UNIX_EPOCH).unwrap().as_millis(),
            "sha512":format!("{:X}", Sha512::digest(b"good"))});
        for (key, value) in [
            ("schemaVersion", json!(2)),
            ("releaseBaseUrl", json!("https://example.org")),
            ("size", json!(5)),
            ("ino", json!(1)),
            ("mtimeMs", json!(1)),
            ("sha512", json!("0".repeat(128))),
        ] {
            let mut invalid = valid.clone();
            invalid[key] = value;
            fs::write(&version, invalid.to_string())?;
            assert!(identify_default_application(&exe).is_none(), "{key}");
        }
        fs::write(&version, valid.to_string())?;
        assert_eq!(
            identify_default_application(&exe),
            Some((DefaultApplication::AntigravityCli, exe.canonicalize()?))
        );
        assert_eq!(
            discover_antigravity(&[], Some(home.path())),
            BTreeSet::from([exe.canonicalize()?])
        );
        fs::write(&exe, b"fake")?;
        File::options()
            .write(true)
            .open(&exe)?
            .set_modified(mtime)?;
        assert!(identify_default_application(&exe).is_none());
        Ok(())
    }

    #[test]
    fn zcode_registration_requires_both_pe_version_and_bundle() -> io::Result<()> {
        let fixture = tempfile::tempdir()?;
        let path = fixture.path().join("ZCode.exe");
        fs::create_dir(fixture.path().join("resources"))?;
        let bundle = fixture.path().join("resources/app.asar");
        fs::write(&bundle, b"fixture")?;
        fs::write(&path, b"missing version resource")?;
        assert!(identify_default_application(&path).is_none());
        let versioned =
            PathBuf::from(std::env::var_os("SystemRoot").unwrap()).join("System32/notepad.exe");
        fs::copy(versioned, &path)?;
        assert_eq!(
            identify_default_application(&path),
            Some((DefaultApplication::Zcode, path.canonicalize()?))
        );
        fs::remove_file(bundle)?;
        assert!(identify_default_application(&path).is_none());
        Ok(())
    }
}
