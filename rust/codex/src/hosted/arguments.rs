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

// The current App reads policy and completes its startup OAuth before opening
// its actual writer. These native helpers must not acquire the writer lock or
// publish a private endpoint: they do not negotiate the stdio host protocol.
pub(super) fn auxiliary_arguments(arguments: &[OsString]) -> bool {
    let Some(mut args) = app_server_arguments(arguments) else {
        return false;
    };
    let mut mode = None;
    let mut client = false;
    let mut sign_out = false;
    while let Some((flag, rest)) = args.split_first() {
        args = match flag.to_str() {
            Some("--print-startup-config" | "--startup-oauth") if mode.is_none() => {
                mode = flag.to_str();
                rest
            }
            Some("--startup-client-info") if !client => {
                let Some((info, remaining)) = rest.split_first() else {
                    return false;
                };
                if info.is_empty() {
                    return false;
                }
                client = true;
                remaining
            }
            Some("--startup-sign-out") if !sign_out => {
                sign_out = true;
                rest
            }
            Some("--analytics-default-enabled") => rest,
            _ => match after_config(flag, rest) {
                Some(remaining) => remaining,
                None => return false,
            },
        };
    }
    client && mode.is_some() && (!sign_out || mode == Some("--print-startup-config"))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn app_startup_helpers_are_transparent_and_cannot_publish_stdio_control() {
        for suffix in [
            vec!["--print-startup-config", "--startup-client-info", "{}"],
            vec!["--startup-oauth", "--startup-client-info", "{}"],
            vec![
                "--print-startup-config",
                "--startup-client-info",
                "{}",
                "--startup-sign-out",
            ],
        ] {
            let mut arguments = vec![
                "-c",
                "features.code_mode_host=true",
                "app-server",
                "--analytics-default-enabled",
            ];
            arguments.extend(suffix);
            let arguments: Vec<OsString> = arguments.into_iter().map(Into::into).collect();
            assert!(auxiliary_arguments(&arguments));
            assert!(!stdio_arguments(&arguments));
            for extra in [
                "--listen=stdio://",
                "--listen=ws://127.0.0.1:9000",
                "--unknown",
                "--startup-client-info",
                "--startup-oauth",
            ] {
                let mut invalid = arguments.clone();
                invalid.push(extra.into());
                assert!(!auxiliary_arguments(&invalid), "{invalid:?}");
            }
        }
        for invalid in [
            vec!["app-server"],
            vec!["app-server", "--startup-client-info", "{}"],
            vec!["app-server", "--startup-oauth"],
            vec!["app-server", "--startup-oauth", "--startup-client-info"],
            vec![
                "app-server",
                "--startup-oauth",
                "--startup-client-info",
                "{}",
                "--startup-sign-out",
            ],
            vec![
                "app-server",
                "--startup-oauth",
                "--print-startup-config",
                "--startup-client-info",
                "{}",
            ],
        ] {
            assert!(!auxiliary_arguments(
                &invalid.into_iter().map(Into::into).collect::<Vec<_>>()
            ));
        }
    }
}
