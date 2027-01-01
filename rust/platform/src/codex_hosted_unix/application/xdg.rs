//! Only a pinned XDG application entry with an exact executable may launch a GUI.
use super::{CHANGED, identity};
use anyhow::{Context, Result, ensure};
use std::{
    collections::BTreeMap,
    fs::File,
    io::Read,
    os::unix::fs::MetadataExt,
    path::{Path, PathBuf},
};
pub(super) struct Entry {
    path: PathBuf,
    executable: PathBuf,
    pin: File,
}
fn pin(path: &Path) -> Result<File> {
    let file = crate::open_readonly_file_nofollow(path)?;
    let metadata = file.metadata()?;
    ensure!(
        metadata.is_file()
            && metadata.nlink() == 1
            && metadata.mode() & 0o6022 == 0
            && (metadata.uid() == 0 || metadata.uid() == crate::secure_fs::effective_uid()),
        CHANGED
    );
    Ok(file)
}
impl Entry {
    pub(super) fn open(path: &Path) -> Result<Self> {
        let path = path.canonicalize()?;
        let mut pin = pin(&path)?;
        let mut text = String::new();
        pin.by_ref().take(64 * 1024 + 1).read_to_string(&mut text)?;
        ensure!(text.len() <= 64 * 1024, CHANGED);
        let executable = executable(&text)?.canonicalize()?;
        let value = Self {
            path,
            executable,
            pin,
        };
        value.verify()?;
        Ok(value)
    }
    pub(super) fn path(&self) -> &Path {
        &self.path
    }
    pub(super) fn executable(&self) -> &Path {
        &self.executable
    }
    pub(super) fn verify(&self) -> Result<()> {
        ensure!(
            identity(&self.pin)? == identity(&pin(&self.path)?)?,
            CHANGED
        );
        Ok(())
    }
}
fn executable(text: &str) -> Result<PathBuf> {
    let mut active = false;
    let mut found = false;
    let mut fields = BTreeMap::new();
    for line in text
        .lines()
        .map(str::trim)
        .filter(|l| !l.is_empty() && !l.starts_with('#'))
    {
        if line.starts_with('[') {
            active = line == "[Desktop Entry]";
            if active {
                ensure!(!found, CHANGED);
                found = true;
            }
            continue;
        }
        if active {
            let (key, value) = line.split_once('=').context(CHANGED)?;
            ensure!(fields.insert(key.trim(), value.trim()).is_none(), CHANGED);
        }
    }
    ensure!(
        found
            && fields.get("Type") == Some(&"Application")
            && fields.get("Hidden").is_none_or(|v| *v == "false")
            && fields.get("Terminal").is_none_or(|v| *v == "false")
            && fields.get("DBusActivatable").is_none_or(|v| *v == "false"),
        CHANGED
    );
    let exec = fields.get("Exec").context(CHANGED)?;
    let mut chars = exec.chars().peekable();
    let quoted = chars.peek() == Some(&'"');
    if quoted {
        chars.next();
    }
    let mut value = String::new();
    let mut closed = !quoted;
    while let Some(c) = chars.next() {
        if quoted && c == '"' {
            closed = true;
            ensure!(chars.peek().is_none_or(|c| c.is_whitespace()), CHANGED);
            break;
        }
        if !quoted && c.is_whitespace() {
            break;
        }
        if c == '\\' && quoted {
            let next = chars.next().context(CHANGED)?;
            ensure!(['\\', '"', '$', '`'].contains(&next), CHANGED);
            value.push(next);
        } else {
            ensure!(
                !c.is_control() && c != '%' && (quoted || !"\"'<>~|&;$*?#()`\\".contains(c)),
                CHANGED
            );
            value.push(c);
        }
    }
    ensure!(
        closed && value.starts_with('/') && !value.chars().any(char::is_control),
        CHANGED
    );
    Ok(PathBuf::from(value))
}
pub(super) fn candidates() -> Vec<PathBuf> {
    let mut roots = Vec::new();
    if let Some(home) = std::env::var_os("XDG_DATA_HOME").filter(|p| Path::new(p).is_absolute()) {
        roots.push(PathBuf::from(home));
    } else if let Some(home) = std::env::var_os("HOME") {
        roots.push(PathBuf::from(home).join(".local/share"));
    }
    if let Some(dirs) = std::env::var_os("XDG_DATA_DIRS") {
        roots.extend(std::env::split_paths(&dirs).filter(|p| p.is_absolute()));
    }
    roots.extend([
        PathBuf::from("/usr/local/share"),
        PathBuf::from("/usr/share"),
    ]);
    let mut paths = Vec::new();
    for root in roots {
        for name in [
            "codex.desktop",
            "Codex.desktop",
            "com.openai.codex.desktop",
            "com.openai.Codex.desktop",
        ] {
            let path = root.join("applications").join(name);
            if path.exists() && !paths.contains(&path) {
                paths.push(path);
            }
        }
    }
    paths
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn desktop_entry_preserves_quoted_executable_and_rejects_ambiguous_activation() -> Result<()> {
        let valid = "[Desktop Entry]\nType=Application\nExec=\"/opt/Codex App/codex\" --flag %U\n";
        assert_eq!(executable(valid)?, PathBuf::from("/opt/Codex App/codex"));
        for text in [
            valid.replace("Type=Application", "Type=Link"),
            valid.replace("/opt/Codex App/codex", "%U"),
            valid.to_owned() + "DBusActivatable=true\n",
            valid.to_owned() + "Exec=/tmp/foreign\n",
            valid.to_owned() + "[Desktop Entry]\n",
            valid.to_owned() + "Terminal=true\n",
            "[Desktop Entry]\nType=Application\nExec=codex\n".into(),
        ] {
            assert!(executable(&text).is_err(), "{text}");
        }
        Ok(())
    }
}
