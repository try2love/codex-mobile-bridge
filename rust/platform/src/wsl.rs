use std::io;

const MAX_DISTRIBUTION_OUTPUT: usize = 64 * 1024;
const MAX_DISTRIBUTION_NAME: usize = 256;

pub fn parse_running_distribution_output(bytes: &[u8]) -> io::Result<Vec<String>> {
    if bytes.len() > MAX_DISTRIBUTION_OUTPUT {
        return Err(invalid_wsl_output());
    }
    let text = if bytes.contains(&0) {
        if !bytes.len().is_multiple_of(2) {
            return Err(invalid_wsl_output());
        }
        let (pairs, _) = bytes.as_chunks::<2>();
        let units = pairs.iter().map(|pair| u16::from_le_bytes(*pair));
        let text =
            String::from_utf16(&units.collect::<Vec<_>>()).map_err(|_| invalid_wsl_output())?;
        text.trim_start_matches('\u{feff}').to_owned()
    } else {
        std::str::from_utf8(bytes)
            .map_err(|_| invalid_wsl_output())?
            .trim_start_matches('\u{feff}')
            .to_owned()
    };

    let mut distributions = Vec::new();
    for line in text.lines() {
        let name = line.trim();
        if name.is_empty() {
            continue;
        }
        if name.len() > MAX_DISTRIBUTION_NAME
            || name.starts_with('-')
            || name.chars().any(char::is_control)
        {
            return Err(invalid_wsl_output());
        }
        if distributions.iter().any(|existing| existing == name) {
            return Err(invalid_wsl_output());
        }
        distributions.push(name.to_owned());
    }
    Ok(distributions)
}

#[cfg(windows)]
pub async fn running_distributions() -> io::Result<Vec<String>> {
    use std::time::Duration;
    let output = tokio::time::timeout(Duration::from_secs(8), wsl_running_list_command().output())
        .await
        .map_err(|_| io::Error::new(io::ErrorKind::TimedOut, "WSL 状态暂未确认"))??;
    if !output.status.success() {
        return Err(io::Error::other("WSL 状态暂未确认"));
    }
    parse_running_distribution_output(&output.stdout)
}

#[cfg(windows)]
fn wsl_running_list_command() -> tokio::process::Command {
    use std::{os::windows::process::CommandExt, process::Stdio};
    use tokio::process::Command;

    let mut command = Command::new("wsl.exe");
    command
        .args(["--list", "--running", "--quiet"])
        .stdin(Stdio::null())
        .stderr(Stdio::null())
        .kill_on_drop(true)
        .as_std_mut()
        .creation_flags(0x08000000);
    command
}

fn invalid_wsl_output() -> io::Error {
    io::Error::new(io::ErrorKind::InvalidData, "WSL 运行发行版清单无效")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[cfg(windows)]
    #[test]
    fn running_list_command_cannot_start_or_execute_in_a_distribution() {
        let command = wsl_running_list_command();
        let arguments = command
            .as_std()
            .get_args()
            .map(|argument| argument.to_string_lossy().into_owned())
            .collect::<Vec<_>>();
        assert_eq!(arguments, ["--list", "--running", "--quiet"]);
    }

    fn utf16le(value: &str) -> Vec<u8> {
        value.encode_utf16().flat_map(u16::to_le_bytes).collect()
    }

    #[test]
    fn parses_running_distribution_names_from_utf16le_output() -> io::Result<()> {
        assert_eq!(
            parse_running_distribution_output(&utf16le("\u{feff}Ubuntu\r\nDebian\r\n"))?,
            vec!["Ubuntu", "Debian"]
        );
        Ok(())
    }

    #[test]
    fn parses_utf8_bom_output_and_allows_no_running_distributions() -> io::Result<()> {
        assert_eq!(
            parse_running_distribution_output(b"\xef\xbb\xbfUbuntu\r\n")?,
            vec!["Ubuntu"]
        );
        assert!(parse_running_distribution_output(b"\r\n")?.is_empty());
        Ok(())
    }

    #[test]
    fn malformed_or_ambiguous_output_is_unknown() {
        assert!(parse_running_distribution_output(&[b'U', 0, b'B']).is_err());
        assert!(parse_running_distribution_output(&[0xff]).is_err());
        assert!(parse_running_distribution_output(b"Ubuntu\nUbuntu\n").is_err());
        assert!(parse_running_distribution_output(b"-oProxyCommand=x\n").is_err());
        assert!(
            parse_running_distribution_output(&vec![b'a'; MAX_DISTRIBUTION_OUTPUT + 1]).is_err()
        );
    }
}
