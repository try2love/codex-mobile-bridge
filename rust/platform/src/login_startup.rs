#[cfg(any(windows, test))]
use std::{io, path::Path};

#[cfg(any(windows, test))]
const RUN_VALUE_NAME: &str = "Codex Mobile Bridge";
#[cfg(any(windows, test))]
const LOGIN_ARGUMENT: &str = "--login-startup";

#[cfg(any(windows, test))]
trait UserRunEntryStore {
    fn read(&mut self) -> io::Result<Option<String>>;
    fn write(&mut self, value: &str) -> io::Result<()>;
    fn delete(&mut self) -> io::Result<()>;
}

#[cfg(any(windows, test))]
fn command(executable: &Path) -> io::Result<String> {
    if !executable.is_absolute() {
        return Err(io::Error::new(
            io::ErrorKind::InvalidInput,
            "Login startup requires an absolute executable path",
        ));
    }
    let executable = executable.to_str().ok_or_else(|| {
        io::Error::new(
            io::ErrorKind::InvalidInput,
            "The executable path cannot be represented as a Windows command",
        )
    })?;
    if executable.contains('"') || executable.contains('\0') {
        return Err(io::Error::new(
            io::ErrorKind::InvalidInput,
            "The executable path contains an invalid command character",
        ));
    }
    Ok(format!("\"{executable}\" {LOGIN_ARGUMENT}"))
}

#[cfg(any(windows, test))]
fn command_matches(actual: &str, expected: &str) -> bool {
    let Some(actual) = actual.strip_prefix('"') else {
        return false;
    };
    let Some(expected) = expected.strip_prefix('"') else {
        return false;
    };
    let Some((actual_executable, actual_arguments)) = actual.split_once("\" ") else {
        return false;
    };
    let Some((expected_executable, expected_arguments)) = expected.split_once("\" ") else {
        return false;
    };
    actual_executable.eq_ignore_ascii_case(expected_executable)
        && actual_arguments == expected_arguments
}

#[cfg(any(windows, test))]
fn enabled(store: &mut impl UserRunEntryStore, executable: &Path) -> io::Result<bool> {
    let expected = command(executable)?;
    Ok(store
        .read()?
        .is_some_and(|actual| command_matches(&actual, &expected)))
}

#[cfg(any(windows, test))]
fn set_enabled(
    store: &mut impl UserRunEntryStore,
    executable: &Path,
    enabled: bool,
) -> io::Result<bool> {
    let expected = command(executable)?;
    if enabled {
        store.write(&expected)?;
    } else if store
        .read()?
        .is_some_and(|actual| command_matches(&actual, &expected))
    {
        store.delete()?;
    }
    self::enabled(store, executable)
}

#[cfg(windows)]
struct WindowsRunEntry;

#[cfg(windows)]
impl UserRunEntryStore for WindowsRunEntry {
    fn read(&mut self) -> io::Result<Option<String>> {
        use winreg::{RegKey, enums::HKEY_CURRENT_USER};

        let current_user = RegKey::predef(HKEY_CURRENT_USER);
        let run_key = match current_user.open_subkey_with_flags(
            "Software\\Microsoft\\Windows\\CurrentVersion\\Run",
            winreg::enums::KEY_QUERY_VALUE,
        ) {
            Ok(key) => key,
            Err(error) if error.kind() == io::ErrorKind::NotFound => return Ok(None),
            Err(error) => return Err(error),
        };
        match run_key.get_value(RUN_VALUE_NAME) {
            Ok(value) => Ok(Some(value)),
            Err(error) if error.kind() == io::ErrorKind::NotFound => Ok(None),
            Err(error) => Err(error),
        }
    }

    fn write(&mut self, value: &str) -> io::Result<()> {
        use winreg::{RegKey, enums::HKEY_CURRENT_USER};

        let current_user = RegKey::predef(HKEY_CURRENT_USER);
        let (run_key, _) = current_user.create_subkey_with_flags(
            "Software\\Microsoft\\Windows\\CurrentVersion\\Run",
            winreg::enums::KEY_SET_VALUE,
        )?;
        run_key.set_value(RUN_VALUE_NAME, &value)
    }

    fn delete(&mut self) -> io::Result<()> {
        use winreg::{RegKey, enums::HKEY_CURRENT_USER};

        let current_user = RegKey::predef(HKEY_CURRENT_USER);
        let run_key = match current_user.open_subkey_with_flags(
            "Software\\Microsoft\\Windows\\CurrentVersion\\Run",
            winreg::enums::KEY_SET_VALUE,
        ) {
            Ok(key) => key,
            Err(error) if error.kind() == io::ErrorKind::NotFound => return Ok(()),
            Err(error) => return Err(error),
        };
        match run_key.delete_value(RUN_VALUE_NAME) {
            Ok(()) => Ok(()),
            Err(error) if error.kind() == io::ErrorKind::NotFound => Ok(()),
            Err(error) => Err(error),
        }
    }
}

#[cfg(windows)]
pub fn login_startup_enabled(executable: &Path) -> io::Result<bool> {
    enabled(&mut WindowsRunEntry, executable)
}

#[cfg(windows)]
pub fn set_login_startup(executable: &Path, enabled: bool) -> io::Result<bool> {
    set_enabled(&mut WindowsRunEntry, executable, enabled)
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::collections::HashMap;

    #[derive(Default)]
    struct MemoryRunEntry {
        values: HashMap<String, String>,
    }

    impl UserRunEntryStore for MemoryRunEntry {
        fn read(&mut self) -> io::Result<Option<String>> {
            Ok(self.values.get(RUN_VALUE_NAME).cloned())
        }

        fn write(&mut self, value: &str) -> io::Result<()> {
            self.values
                .insert(RUN_VALUE_NAME.to_owned(), value.to_owned());
            Ok(())
        }

        fn delete(&mut self) -> io::Result<()> {
            self.values.remove(RUN_VALUE_NAME);
            Ok(())
        }
    }

    #[test]
    fn run_command_quotes_absolute_executable_paths_with_spaces() {
        let root = tempfile::tempdir().unwrap();
        let executable = root.path().join("Program Files").join("Bridge.exe");
        let expected = format!("\"{}\" --login-startup", executable.display());

        assert_eq!(command(&executable).unwrap(), expected);
        assert!(command(Path::new("relative\\Bridge.exe")).is_err());
    }

    #[test]
    fn enabling_and_disabling_only_changes_the_bridge_run_value() {
        let root = tempfile::tempdir().unwrap();
        let executable = root.path().join("Codex Mobile Bridge.exe");
        let mut store = MemoryRunEntry::default();
        store
            .values
            .insert("Another Application".into(), "other.exe".into());

        assert!(!enabled(&mut store, &executable).unwrap());
        assert!(set_enabled(&mut store, &executable, true).unwrap());
        assert_eq!(
            store.values.get(RUN_VALUE_NAME),
            Some(&command(&executable).unwrap())
        );
        assert_eq!(
            store.values.get("Another Application").map(String::as_str),
            Some("other.exe")
        );
        assert!(!set_enabled(&mut store, &executable, false).unwrap());
        assert!(!store.values.contains_key(RUN_VALUE_NAME));
        assert_eq!(
            store.values.get("Another Application").map(String::as_str),
            Some("other.exe")
        );
    }

    #[test]
    fn status_requires_the_current_executable_and_login_argument() {
        let root = tempfile::tempdir().unwrap();
        let executable = root.path().join("Codex Mobile Bridge.exe");
        let mut store = MemoryRunEntry::default();
        store.values.insert(
            RUN_VALUE_NAME.into(),
            format!("\"{}\"", root.path().join("Different.exe").display()),
        );
        assert!(!enabled(&mut store, &executable).unwrap());

        let stale_command = format!("\"{}\" --legacy-startup", executable.display());
        store
            .values
            .insert(RUN_VALUE_NAME.into(), stale_command.clone());
        assert!(!enabled(&mut store, &executable).unwrap());
        assert!(!set_enabled(&mut store, &executable, false).unwrap());
        assert_eq!(
            store.values.get(RUN_VALUE_NAME).map(String::as_str),
            Some(stale_command.as_str())
        );
    }
}
