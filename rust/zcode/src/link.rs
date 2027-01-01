use serde::{Deserialize, Serialize};
use std::fmt;
use url::Url;

const ORIGIN_HOST: &str = "zcode.z.ai";
pub(super) const REMOTE_PATH: &str = "/remote/v4";
const MAX_DEVICE_ID_BYTES: usize = 128;

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct RemoteLink {
    pub url: String,
    pub sid: String,
    pub mid: String,
}

impl RemoteLink {
    pub fn require_local_mid(&self, local_mid: &str) -> Result<(), LinkError> {
        if !valid_device_id(local_mid) {
            return Err(LinkError::InvalidLocalMid);
        }
        if self.mid != local_mid {
            return Err(LinkError::LocalDeviceMismatch);
        }
        Ok(())
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum LinkError {
    InvalidUrl,
    InvalidOfficialLink,
    MissingDeviceInfo,
    InvalidLocalMid,
    LocalDeviceMismatch,
}

impl fmt::Display for LinkError {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter.write_str(match self {
            Self::InvalidUrl => "请粘贴 ZCode 原 App 的官方远控链接。",
            Self::InvalidOfficialLink => "请使用 ZCode 原 App 提供的官方远控链接。",
            Self::MissingDeviceInfo => "官方远控链接缺少设备信息。",
            Self::InvalidLocalMid => "本机 ZCode 设备标识无效。",
            Self::LocalDeviceMismatch => {
                "此实验只接入本机 ZCode，请使用本机原 App 的官方远控链接。"
            }
        })
    }
}

impl std::error::Error for LinkError {}

pub fn parse_link(value: &str) -> Result<RemoteLink, LinkError> {
    let (url, sid, mid) = parse_remote_url(value)?;
    Ok(RemoteLink {
        url: url.into(),
        sid,
        mid,
    })
}

pub(super) fn parse_remote_url(value: &str) -> Result<(Url, String, String), LinkError> {
    let input = value.trim_matches(|character: char| character <= '\u{20}');
    let url = Url::parse(input).map_err(|_| LinkError::InvalidUrl)?;

    if has_user_info(input)
        || url.scheme() != "https"
        || url.host_str() != Some(ORIGIN_HOST)
        || url.port_or_known_default() != Some(443)
        || url.path() != REMOTE_PATH
        || url.fragment().is_some()
    {
        return Err(LinkError::InvalidOfficialLink);
    }

    let mut sid = None;
    let mut mid = None;
    let mut seen_name = None;
    let mut seen_app_version = None;

    for (key, value) in url.query_pairs() {
        match key.as_ref() {
            "sid" => assign_once(&mut sid, value.into_owned())?,
            "mid" => assign_once(&mut mid, value.into_owned())?,
            "name" => assign_once(&mut seen_name, ())?,
            "app_version" => assign_once(&mut seen_app_version, ())?,
            _ => return Err(LinkError::InvalidOfficialLink),
        }
    }

    let sid = sid.ok_or(LinkError::MissingDeviceInfo)?;
    let mid = mid.ok_or(LinkError::MissingDeviceInfo)?;
    if !valid_device_id(&sid) || !valid_device_id(&mid) {
        return Err(LinkError::MissingDeviceInfo);
    }

    Ok((url, sid, mid))
}

fn assign_once<T>(slot: &mut Option<T>, value: T) -> Result<(), LinkError> {
    if slot.replace(value).is_some() {
        Err(LinkError::InvalidOfficialLink)
    } else {
        Ok(())
    }
}

fn valid_device_id(value: &str) -> bool {
    !value.is_empty() && value.len() <= MAX_DEVICE_ID_BYTES && value.trim() == value
}

fn has_user_info(value: &str) -> bool {
    let Some((scheme, rest)) = value.split_once(':') else {
        return false;
    };
    if !scheme.eq_ignore_ascii_case("https") {
        return false;
    }
    let authority = rest
        .trim_start_matches(['/', '\\'])
        .split(['/', '\\', '?', '#'])
        .next()
        .unwrap_or_default();
    authority.contains('@')
}

#[cfg(test)]
mod tests {
    use super::{LinkError, parse_link};

    const VALID_LINK: &str = "https://zcode.z.ai/remote/v4?sid=session-1&mid=device-1";

    #[test]
    fn parses_and_canonicalizes_the_official_remote_link() {
        let parsed = parse_link(" https://ZCODE.Z.AI:443/remote/./v4?sid=session-1&mid=device-1# ")
            .expect_err("even an empty fragment is forbidden");
        assert_eq!(parsed, LinkError::InvalidOfficialLink);

        let parsed = parse_link(
            " https://ZCODE.Z.AI:443/remote/./v4?sid=session-1&mid=device-1&name=a%20b&app_version=1 ",
        )
        .expect("canonical official URL should parse");
        assert_eq!(
            parsed.url,
            "https://zcode.z.ai/remote/v4?sid=session-1&mid=device-1&name=a%20b&app_version=1"
        );
        assert_eq!(parsed.sid, "session-1");
        assert_eq!(parsed.mid, "device-1");
    }

    #[test]
    fn rejects_invalid_urls_and_official_link_identity() {
        for value in [
            "http://zcode.z.ai/remote/v4?sid=s&mid=m",
            "https://evil.test/remote/v4?sid=s&mid=m",
            "https://zcode.z.ai:444/remote/v4?sid=s&mid=m",
            "https://zcode.z.ai/remote/v3?sid=s&mid=m",
            "https://zcode.z.ai/remote/v4/?sid=s&mid=m",
            "https://user@zcode.z.ai/remote/v4?sid=s&mid=m",
            "https://:password@zcode.z.ai/remote/v4?sid=s&mid=m",
            "https://@zcode.z.ai/remote/v4?sid=s&mid=m",
            "https:////@zcode.z.ai/remote/v4?sid=s&mid=m",
            "https://zcode.z.ai/remote/v4?sid=s&mid=m#fragment",
            "https://zcode.z.ai/remote/v4?sid=s&mid=m#",
            "https://zcode.z.ai/remote/v4?sid=s&mid=m&unknown=x",
            "https://zcode.z.ai/remote/v4?sid=s&sid=t&mid=m",
            "https://zcode.z.ai/remote/v4?sid=s&%73id=t&mid=m",
            "https://zcode.z.ai/remote/v4?sid=s&mid=m&name=first&name=second",
            "https://zcode.z.ai/remote/v4?sid=s&mid=m&app_version=1&app_version=2",
        ] {
            assert_eq!(
                parse_link(value),
                Err(LinkError::InvalidOfficialLink),
                "accepted invalid official link: {value}"
            );
        }
        assert_eq!(parse_link("not a URL"), Err(LinkError::InvalidUrl));
        assert_eq!(parse_link("invalid"), Err(LinkError::InvalidUrl));
    }

    #[test]
    fn rejects_missing_empty_whitespace_and_oversized_device_ids() {
        for value in [
            "https://zcode.z.ai/remote/v4",
            "https://zcode.z.ai/remote/v4?sid=s",
            "https://zcode.z.ai/remote/v4?mid=m",
            "https://zcode.z.ai/remote/v4?sid=&mid=m",
            "https://zcode.z.ai/remote/v4?sid=s&mid=",
            "https://zcode.z.ai/remote/v4?sid=%20s&mid=m",
            "https://zcode.z.ai/remote/v4?sid=s&mid=m%20",
            &format!("https://zcode.z.ai/remote/v4?sid={}&mid=m", "s".repeat(129)),
            &format!("https://zcode.z.ai/remote/v4?sid=s&mid={}", "m".repeat(129)),
        ] {
            assert_eq!(
                parse_link(value),
                Err(LinkError::MissingDeviceInfo),
                "accepted link with invalid device ID: {value}"
            );
        }

        assert!(
            parse_link(&format!(
                "https://zcode.z.ai/remote/v4?sid={}&mid={}",
                "s".repeat(128),
                "m".repeat(128)
            ))
            .is_ok()
        );
        assert!(
            parse_link(&format!(
                "https://zcode.z.ai/remote/v4?sid={}&mid=m",
                "é".repeat(64)
            ))
            .is_ok()
        );
        assert_eq!(
            parse_link(&format!(
                "https://zcode.z.ai/remote/v4?sid={}&mid=m",
                "é".repeat(65)
            )),
            Err(LinkError::MissingDeviceInfo)
        );
    }

    #[test]
    fn requires_an_exact_valid_local_mid() {
        let link = parse_link(VALID_LINK).expect("fixture link should parse");
        assert_eq!(link.require_local_mid("device-1"), Ok(()));
        assert_eq!(
            link.require_local_mid("another-device"),
            Err(LinkError::LocalDeviceMismatch)
        );
        assert_eq!(
            link.require_local_mid(" device-1"),
            Err(LinkError::InvalidLocalMid)
        );
        assert_eq!(link.require_local_mid(""), Err(LinkError::InvalidLocalMid));
        assert_eq!(
            link.require_local_mid(&"m".repeat(129)),
            Err(LinkError::InvalidLocalMid)
        );
    }
}
