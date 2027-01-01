//! Fixed user environment value. The guard serializes Bridge writers across homes.
use crate::codex_private::{LaunchEnvironmentLock, PrivateUser};
use anyhow::{Context, Result, ensure};
use serde::{Deserialize, Serialize};
use std::{io::ErrorKind, path::Path};
use winreg::{
    RegKey,
    enums::{HKEY_CURRENT_USER, KEY_QUERY_VALUE, KEY_SET_VALUE, REG_EXPAND_SZ, REG_SZ},
    types::ToRegValue,
};

const KEY: &str = "CODEX_CLI_PATH";
const CHANGED: &str = "Codex 普通启动环境已变化，保留现有配置";

#[derive(Clone, Debug, Eq, PartialEq, Deserialize, Serialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct CodexLaunchValue {
    value: String,
    expandable: bool,
}

impl CodexLaunchValue {
    pub fn for_path(path: &Path) -> Result<Self> {
        let value = path
            .to_str()
            .context("普通启动组件路径编码无效")?
            .to_owned();
        ensure!(
            path.is_absolute() && !value.is_empty() && !value.contains('\0'),
            CHANGED
        );
        Ok(Self {
            value,
            expandable: false,
        })
    }
    pub fn is_empty(&self) -> bool {
        self.value.is_empty()
    }
}

pub struct CodexLaunchEnvironment {
    root: RegKey,
    key: String,
    notify: bool,
    _lock: LaunchEnvironmentLock,
}

impl CodexLaunchEnvironment {
    pub fn open() -> Result<Self> {
        Ok(Self {
            root: RegKey::predef(HKEY_CURRENT_USER),
            key: "Environment".into(),
            notify: true,
            _lock: PrivateUser::current()?.lock_launch_environment()?,
        })
    }

    pub fn capture(&self) -> Result<Option<CodexLaunchValue>> {
        let key = match self.root.open_subkey_with_flags(&self.key, KEY_QUERY_VALUE) {
            Ok(key) => key,
            Err(error) if error.kind() == ErrorKind::NotFound => return Ok(None),
            Err(error) => return Err(error.into()),
        };
        let raw = match key.get_raw_value(KEY) {
            Ok(raw) => raw,
            Err(error) if error.kind() == ErrorKind::NotFound => return Ok(None),
            Err(error) => return Err(error.into()),
        };
        ensure!(matches!(raw.vtype, REG_SZ | REG_EXPAND_SZ), CHANGED);
        let bytes = raw.bytes.as_ref();
        ensure!(
            bytes.len() >= 2 && bytes.len() <= 65536 && bytes.len() % 2 == 0,
            CHANGED
        );
        let units = bytes
            .as_chunks::<2>()
            .0
            .iter()
            .map(|pair| u16::from_le_bytes([pair[0], pair[1]]))
            .collect::<Vec<_>>();
        ensure!(
            units.last() == Some(&0) && !units[..units.len() - 1].contains(&0),
            CHANGED
        );
        let value = String::from_utf16(&units[..units.len() - 1]).context(CHANGED)?;
        Ok(Some(CodexLaunchValue {
            value,
            expandable: raw.vtype == REG_EXPAND_SZ,
        }))
    }

    pub fn replace(
        &self,
        expected: Option<&CodexLaunchValue>,
        replacement: Option<&CodexLaunchValue>,
    ) -> Result<()> {
        ensure!(self.capture()?.as_ref() == expected, CHANGED);
        let (key, _) = self
            .root
            .create_subkey_with_flags(&self.key, KEY_QUERY_VALUE | KEY_SET_VALUE)?;
        ensure!(self.capture()?.as_ref() == expected, CHANGED);
        match replacement {
            Some(value) => {
                ensure!(
                    !value.value.contains('\0') && value.value.encode_utf16().count() < 32768,
                    CHANGED
                );
                let mut raw = value.value.to_reg_value();
                raw.vtype = if value.expandable {
                    REG_EXPAND_SZ
                } else {
                    REG_SZ
                };
                key.set_raw_value(KEY, &raw)?;
            }
            None => match key.delete_value(KEY) {
                Ok(()) => (),
                Err(error) if error.kind() == ErrorKind::NotFound => (),
                Err(error) => return Err(error.into()),
            },
        }
        ensure!(self.capture()?.as_ref() == replacement, CHANGED);
        if self.notify {
            broadcast();
        }
        Ok(())
    }
}

fn broadcast() {
    use windows_sys::Win32::UI::WindowsAndMessaging::{
        HWND_BROADCAST, SMTO_ABORTIFHUNG, SendMessageTimeoutW, WM_SETTINGCHANGE,
    };
    let value = "Environment".encode_utf16().chain([0]).collect::<Vec<_>>();
    let mut result = 0;
    // The registry is authoritative. A shell timeout does not replay the write.
    unsafe {
        SendMessageTimeoutW(
            HWND_BROADCAST,
            WM_SETTINGCHANGE,
            0,
            value.as_ptr() as isize,
            SMTO_ABORTIFHUNG,
            2000,
            &mut result,
        );
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    static SERIAL: std::sync::Mutex<()> = std::sync::Mutex::new(());

    #[test]
    fn exact_types_and_foreign_changes_survive_conditional_restore() -> Result<()> {
        let _serial = SERIAL.lock().unwrap();
        let mut environment = CodexLaunchEnvironment::open()?;
        environment.key = format!(
            "Software\\CodexMobileBridge\\Tests\\{}",
            uuid::Uuid::new_v4()
        );
        environment.notify = false;
        let run = (|| {
            assert_eq!(environment.capture()?, None);
            let original = CodexLaunchValue {
                value: String::new(),
                expandable: true,
            };
            let managed =
                CodexLaunchValue::for_path(Path::new(r"C:\private dir\bridge-codex-hosted.exe"))?;
            environment.replace(None, Some(&original))?;
            environment.replace(Some(&original), Some(&managed))?;
            assert!(environment.replace(Some(&original), None).is_err());
            assert_eq!(environment.capture()?, Some(managed.clone()));
            environment.replace(Some(&managed), Some(&original))?;
            assert_eq!(environment.capture()?, Some(original.clone()));
            environment.replace(Some(&original), None)?;
            assert_eq!(environment.capture()?, None);
            let key = environment
                .root
                .open_subkey_with_flags(&environment.key, KEY_QUERY_VALUE | KEY_SET_VALUE)?;
            key.set_value(KEY, &42u32)?;
            assert!(environment.capture().is_err());
            assert!(environment.replace(None, None).is_err());
            assert_eq!(key.get_value::<u32, _>(KEY)?, 42);
            let malformed = winreg::RegValue {
                bytes: vec![0, 216, 0, 0].into(),
                vtype: REG_SZ,
            };
            key.set_raw_value(KEY, &malformed)?;
            assert!(environment.capture().is_err());
            assert!(environment.replace(None, None).is_err());
            assert_eq!(key.get_raw_value(KEY)?.bytes, malformed.bytes);
            Ok(())
        })();
        environment.root.delete_subkey_all(&environment.key)?;
        run
    }

    #[test]
    fn registration_lock_excludes_another_thread_and_releases_on_drop() -> Result<()> {
        let _serial = SERIAL.lock().unwrap();
        let guard = CodexLaunchEnvironment::open()?;
        let blocked = std::thread::spawn(|| CodexLaunchEnvironment::open().is_err())
            .join()
            .unwrap();
        assert!(blocked);
        drop(guard);
        let _next = CodexLaunchEnvironment::open()?;
        Ok(())
    }
}
