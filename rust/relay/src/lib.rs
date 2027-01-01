//! Optional, headless shared transport for personal Codex gateways.

pub mod admin;
pub mod assets;
pub mod http_framing;
pub mod protocol;
pub mod registry;
pub mod server;
pub mod stream;

use anyhow::{Context, Result, bail};
use registry::Registry;
use serde_json::json;
use server::RunningRelay;
use std::path::PathBuf;
use std::time::Duration;

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum RelayCommand {
    Invite {
        owner: String,
        hours: i64,
    },
    Devices,
    AdminToken,
    Revoke {
        device_id: String,
    },
    Serve {
        origin: String,
        host: String,
        port: u16,
        test_http: bool,
    },
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CliArgs {
    pub data_dir: PathBuf,
    pub command: RelayCommand,
}

pub fn parse_cli_args<I, S>(args: I) -> Result<CliArgs>
where
    I: IntoIterator<Item = S>,
    S: Into<String>,
{
    let tokens: Vec<String> = args.into_iter().map(Into::into).collect();
    let mut idx = 0;
    let mut data_dir: Option<PathBuf> = None;

    while idx < tokens.len() {
        match tokens[idx].as_str() {
            "--data-dir" => {
                idx += 1;
                let value = tokens
                    .get(idx)
                    .context("argument --data-dir: expected one argument")?;
                data_dir = Some(PathBuf::from(value));
                idx += 1;
            }
            flag if flag.starts_with("--data-dir=") => {
                data_dir = Some(PathBuf::from(&flag["--data-dir=".len()..]));
                idx += 1;
            }
            "-h" | "--help" => bail!("{}", usage_text()),
            _ => break,
        }
    }

    let subcommand = tokens
        .get(idx)
        .with_context(|| format!("command required\n{}", usage_text()))?
        .as_str();
    idx += 1;

    let command = match subcommand {
        "invite" => {
            let mut owner: Option<String> = None;
            let mut hours: i64 = 24;
            while idx < tokens.len() {
                match tokens[idx].as_str() {
                    "--owner" => {
                        idx += 1;
                        owner = Some(
                            tokens
                                .get(idx)
                                .context("argument --owner: expected one argument")?
                                .clone(),
                        );
                        idx += 1;
                    }
                    "--hours" => {
                        idx += 1;
                        let raw = tokens
                            .get(idx)
                            .context("argument --hours: expected int value")?;
                        hours = raw.parse().context("argument --hours: invalid int value")?;
                        idx += 1;
                    }
                    "--data-dir" => {
                        idx += 1;
                        data_dir = Some(PathBuf::from(
                            tokens
                                .get(idx)
                                .context("argument --data-dir: expected one argument")?,
                        ));
                        idx += 1;
                    }
                    other => bail!("unrecognized invite argument: {other}"),
                }
            }
            RelayCommand::Invite {
                owner: owner.context("the following arguments are required: --owner")?,
                hours,
            }
        }
        "devices" => {
            if idx < tokens.len() {
                bail!("unrecognized devices argument: {}", tokens[idx]);
            }
            RelayCommand::Devices
        }
        "admin-token" => {
            if idx < tokens.len() {
                bail!("unrecognized admin-token argument: {}", tokens[idx]);
            }
            RelayCommand::AdminToken
        }
        "revoke" => {
            let device_id = tokens
                .get(idx)
                .context("the following arguments are required: device_id")?
                .clone();
            idx += 1;
            if idx < tokens.len() {
                bail!("unrecognized revoke argument: {}", tokens[idx]);
            }
            RelayCommand::Revoke { device_id }
        }
        "serve" => {
            let mut origin: Option<String> = None;
            let mut host = "127.0.0.1".to_owned();
            let mut port: u16 = 18790;
            let mut test_http = false;
            while idx < tokens.len() {
                match tokens[idx].as_str() {
                    "--origin" => {
                        idx += 1;
                        origin = Some(
                            tokens
                                .get(idx)
                                .context("argument --origin: expected one argument")?
                                .clone(),
                        );
                        idx += 1;
                    }
                    "--host" => {
                        idx += 1;
                        host = tokens
                            .get(idx)
                            .context("argument --host: expected one argument")?
                            .clone();
                        idx += 1;
                    }
                    "--port" => {
                        idx += 1;
                        port = tokens
                            .get(idx)
                            .context("argument --port: expected port")?
                            .parse()
                            .context("argument --port: invalid port")?;
                        idx += 1;
                    }
                    "--test-http" => {
                        test_http = true;
                        idx += 1;
                    }
                    "--data-dir" => {
                        idx += 1;
                        data_dir = Some(PathBuf::from(
                            tokens
                                .get(idx)
                                .context("argument --data-dir: expected one argument")?,
                        ));
                        idx += 1;
                    }
                    other => bail!("unrecognized serve argument: {other}"),
                }
            }
            RelayCommand::Serve {
                origin: origin.context("the following arguments are required: --origin")?,
                host,
                port,
                test_http,
            }
        }
        other => bail!("invalid choice: '{other}'\n{}", usage_text()),
    };

    let data_dir = data_dir.context("the following arguments are required: --data-dir")?;
    Ok(CliArgs { data_dir, command })
}

pub fn usage_text() -> &'static str {
    "usage: bridge-relay --data-dir DATA_DIR {invite,devices,admin-token,revoke,serve} ..."
}

pub async fn run_cli(cli: CliArgs) -> Result<()> {
    #[cfg(unix)]
    unsafe {
        libc_umask_0077();
    }
    match cli.command {
        RelayCommand::Serve {
            origin,
            host,
            port,
            test_http,
        } => {
            let running = RunningRelay::start(
                &cli.data_dir,
                &origin,
                &host,
                port,
                test_http,
                Duration::from_secs(90),
            )
            .await?;
            println!(
                "Web admin: {}/relay/admin/",
                running.state.origin().trim_end_matches('/')
            );
            tokio::signal::ctrl_c().await?;
            running.stop().await;
            Ok(())
        }
        RelayCommand::Invite { owner, hours } => {
            let registry = Registry::open(&cli.data_dir)?;
            let value = registry.invite(&owner, hours)?;
            println!("{}", serde_json::to_string(&value)?);
            Ok(())
        }
        RelayCommand::Devices => {
            let registry = Registry::open(&cli.data_dir)?;
            let value = registry.devices()?;
            println!("{}", serde_json::to_string(&value)?);
            Ok(())
        }
        RelayCommand::AdminToken => {
            let registry = Registry::open(&cli.data_dir)?;
            let secret = registry.rotate_admin_token()?;
            println!(
                "{}",
                serde_json::to_string(&json!({ "adminToken": secret }))?
            );
            Ok(())
        }
        RelayCommand::Revoke { device_id } => {
            let registry = Registry::open(&cli.data_dir)?;
            registry.revoke(&device_id)?;
            println!(
                "{}",
                serde_json::to_string(&json!({ "revoked": device_id }))?
            );
            Ok(())
        }
    }
}

#[cfg(unix)]
unsafe fn libc_umask_0077() {
    unsafe extern "C" {
        fn umask(mask: u32) -> u32;
    }
    unsafe {
        umask(0o077);
    }
}
