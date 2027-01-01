use super::{bundled_codex_runtime, safe_file_under, safe_root};
use std::{
    ffi::OsString,
    io,
    os::windows::ffi::OsStringExt,
    path::{Path, PathBuf},
    ptr,
};
use windows_sys::Win32::{
    Foundation::ERROR_SUCCESS,
    Storage::Packaging::Appx::{
        GetPackagePathByFullName, GetPackagesByPackageFamily, PACKAGE_FULL_NAME_MAX_LENGTH,
    },
};

pub(super) const CODEX: &str = "OpenAI.Codex_2p2nqsd0c76g0";
pub(super) const CODEX_GUI: &[&str] = &["ChatGPT.exe", "Codex.exe"];
pub(super) const CLAUDE: &str = "Claude_pzs8sxrjxfjjc";

// Query the current user's registrations directly. WindowsApps may not be enumerable.
pub(super) fn roots(family: &str) -> io::Result<Vec<PathBuf>> {
    const LIMIT: usize = 64;
    let family: Vec<_> = family.encode_utf16().chain([0]).collect();
    let mut names = [ptr::null_mut(); LIMIT];
    let mut buffer = vec![0u16; LIMIT * (PACKAGE_FULL_NAME_MAX_LENGTH as usize + 1)];
    let mut count = names.len() as u32;
    let mut length = buffer.len() as u32;
    // SAFETY: Both arrays have the declared capacities. Returned names point into
    // buffer, which remains live and unmodified for every path lookup below.
    let result = unsafe {
        GetPackagesByPackageFamily(
            family.as_ptr(),
            &mut count,
            names.as_mut_ptr(),
            &mut length,
            buffer.as_mut_ptr(),
        )
    };
    if result != ERROR_SUCCESS {
        return Err(io::Error::from_raw_os_error(result as i32));
    }
    let mut roots = Vec::new();
    let mut path = vec![0u16; 32768];
    for name in names.into_iter().take(count as usize) {
        let mut size = path.len() as u32;
        // SAFETY: A successful family query supplied this NUL-terminated full name.
        let result = unsafe { GetPackagePathByFullName(name, &mut size, path.as_mut_ptr()) };
        if result != ERROR_SUCCESS || size < 2 || size as usize > path.len() {
            continue;
        }
        let directory = PathBuf::from(OsString::from_wide(&path[..size as usize - 1]));
        if let Ok(Some(root)) = safe_root(&directory) {
            roots.push(root);
        }
    }
    Ok(roots)
}

pub(super) fn gui(root: &Path, executables: &[&str]) -> io::Result<Option<PathBuf>> {
    // A package can contain both a GUI and a CLI named codex.exe or claude.exe.
    if safe_file_under(root, "app/resources/app.asar".into())?.is_none()
        && safe_file_under(root, "app/resources/app/package.json".into())?.is_none()
    {
        return Ok(None);
    }
    for executable in executables {
        if let Some(path) = safe_file_under(root, Path::new("app").join(executable))? {
            return Ok(Some(path));
        }
    }
    Ok(None)
}

pub(super) fn codex_runtime(roots: &[PathBuf]) -> Option<PathBuf> {
    let mut candidates = roots
        .iter()
        .filter_map(|root| bundled_codex_runtime(&root.join("app")).ok().flatten());
    let selected = candidates.next()?;
    candidates
        .all(|other| other == selected)
        .then_some(selected)
}

// WindowsApps can deny directory handles even when the current user's registered
// package is readable. Only the two exact images in that package can use its root.
pub(super) fn codex_image_directory(
    package: &Path,
    image: &Path,
) -> anyhow::Result<crate::LocalDirectoryIdentity> {
    use crate::inspect_local_directory;
    use anyhow::{Context, ensure};

    const CHANGED: &str = "Codex 安装包或内置程序已变化";
    let app = package.join("app");
    let resources = app.join("resources");
    let inspect = || -> io::Result<_> {
        Ok((
            inspect_local_directory(package)?,
            inspect_local_directory(&app)?,
            inspect_local_directory(&resources)?,
        ))
    };
    let before = inspect()?;
    let desktop = gui(package, CODEX_GUI)?.context(CHANGED)?;
    let native = bundled_codex_runtime(&app)?.context(CHANGED)?;
    ensure!(inspect()? == before, CHANGED);
    if image == desktop {
        Ok(before.1)
    } else {
        ensure!(image == native, CHANGED);
        Ok(before.2)
    }
}
