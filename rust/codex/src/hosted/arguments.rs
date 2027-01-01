//! Shared original-App stdio argument admission.
use std::ffi::OsString;

pub(super) fn app_server_arguments(mut args: &[OsString]) -> Option<&[OsString]> {
    while let Some((flag, rest)) = args.split_first() {
        if flag == "app-server" {
            return Some(rest);
        }
        args = after_config(flag, rest)?;
    }
    None
}

fn after_config<'a>(flag: &OsString, rest: &'a [OsString]) -> Option<&'a [OsString]> {
    let (setting, remaining) = match flag.to_str()? {
        "-c" | "--config" => {
            let (value, args) = rest.split_first()?;
            (value.to_str()?, args)
        }
        other => (other.strip_prefix("--config=")?, rest),
    };
    let (key, _) = setting.split_once('=')?;
    (!key.trim().is_empty() && !key.starts_with('-')).then_some(remaining)
}

pub(super) fn stdio_arguments(arguments: &[OsString]) -> bool {
    let Some(mut args) = app_server_arguments(arguments) else {
        return false;
    };
    let mut listen = false;
    while let Some((flag, rest)) = args.split_first() {
        args = match flag.to_str() {
            Some("--analytics-default-enabled") => rest,
            Some("--listen" | "--listen=stdio://") if !listen => {
                listen = true;
                if flag == "--listen" {
                    let Some((address, args)) = rest.split_first() else {
                        return false;
                    };
                    if address != "stdio://" {
                        return false;
                    }
                    args
                } else {
                    rest
                }
            }
            _ => match after_config(flag, rest) {
                Some(remaining) => remaining,
                None => return false,
            },
        };
    }
    true
}
