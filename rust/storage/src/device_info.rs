//! Readable client-reported device details; never an authentication signal.
use serde::{Deserialize, Serialize};

const MAX_AGENT_BYTES: usize = 512;
const MAX_TOKEN_VALUE_BYTES: usize = 160;
const MAX_FIELD_CHARS: usize = 120;
const MAX_DEVICE_NAME_CHARS: usize = 80;

#[derive(Clone, Copy, Debug, Deserialize, Eq, PartialEq, Serialize)]
#[serde(rename_all = "lowercase")]
pub enum DeviceKind {
    App,
    Browser,
}

#[derive(Clone, Debug, Deserialize, Eq, PartialEq, Serialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct DeviceInfo {
    pub kind: DeviceKind,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub platform: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub model: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub os_version: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub build: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub app_version: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub browser: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub browser_version: Option<String>,
}

/// Only selects lifetime AFTER authentication; this is not proof of identity.
pub fn is_mobile_client(user_agent: &str) -> bool {
    let agent = bounded_user_agent(user_agent);
    parse_mobile_marker(agent).is_some()
}

pub fn describe_device(user_agent: &str) -> DeviceInfo {
    let agent = bounded_user_agent(user_agent);
    if let Some((raw_version, platform)) = parse_mobile_marker(agent) {
        let model =
            find_whitespace_token(agent, "BridgeModel/").and_then(sanitize_percent_encoded_field);
        let os_version =
            find_whitespace_token(agent, "BridgeOS/").and_then(sanitize_percent_encoded_field);
        let build =
            find_whitespace_token(agent, "BridgeBuild/").and_then(sanitize_percent_encoded_field);
        // 0.1 in legacy clients was a protocol marker, not their installed version.
        let app_version = build
            .as_ref()
            .filter(|value| !value.is_empty())
            .map(|_| raw_version.to_owned());
        return DeviceInfo {
            kind: DeviceKind::App,
            platform: Some(platform.to_owned()),
            model,
            os_version,
            build,
            app_version,
            browser: None,
            browser_version: None,
        };
    }

    let (browser, browser_version) = detect_browser(agent)
        .map(|(name, version)| (Some(name.to_owned()), Some(version.to_owned())))
        .unwrap_or((None, None));
    let platform = detect_browser_platform(agent).map(str::to_owned);

    DeviceInfo {
        kind: DeviceKind::Browser,
        platform,
        model: None,
        os_version: None,
        build: None,
        app_version: None,
        browser,
        browser_version,
    }
}

pub fn refresh_device(previous: Option<&DeviceInfo>, user_agent: &str) -> DeviceInfo {
    let incoming = describe_device(user_agent);
    if let Some(previous) = previous
        && previous.kind == DeviceKind::App
    {
        if incoming.kind != DeviceKind::App {
            return previous.clone();
        }
        if incoming.platform == previous.platform {
            return DeviceInfo {
                kind: DeviceKind::App,
                platform: incoming.platform.or_else(|| previous.platform.clone()),
                model: incoming.model.or_else(|| previous.model.clone()),
                os_version: incoming.os_version.or_else(|| previous.os_version.clone()),
                build: incoming.build.or_else(|| previous.build.clone()),
                app_version: incoming
                    .app_version
                    .or_else(|| previous.app_version.clone()),
                browser: incoming.browser.or_else(|| previous.browser.clone()),
                browser_version: incoming
                    .browser_version
                    .or_else(|| previous.browser_version.clone()),
            };
        }
    }
    incoming
}

pub fn validate_device_name(name: &str) -> anyhow::Result<String> {
    let trimmed = name.trim();
    anyhow::ensure!(
        trimmed.chars().count() <= MAX_DEVICE_NAME_CHARS && name.chars().all(is_printable_char),
        "设备名称无效，请输入不超过 80 个可见字符"
    );
    Ok(trimmed.to_owned())
}

pub fn bounded_user_agent(user_agent: &str) -> &str {
    &user_agent[..user_agent.floor_char_boundary(MAX_AGENT_BYTES)]
}

fn parse_mobile_marker(agent: &str) -> Option<(&str, &'static str)> {
    for token in agent.split_whitespace() {
        let Some(rest) = token.strip_prefix("BridgeMobile/") else {
            continue;
        };
        for platform in ["iOS", "Android", "HarmonyOS"] {
            if let Some(version_with_dash) = rest.strip_suffix(platform)
                && let Some(version) = version_with_dash.strip_suffix('-')
                && !version.is_empty()
                && version.chars().all(is_mobile_version_char)
            {
                return Some((version, platform));
            }
        }
    }
    None
}

fn is_mobile_version_char(ch: char) -> bool {
    ch.is_alphanumeric() || matches!(ch, '_' | '.' | '-')
}

fn find_whitespace_token<'a>(agent: &'a str, prefix: &str) -> Option<&'a str> {
    for token in agent.split_whitespace() {
        if let Some(value) = token.strip_prefix(prefix)
            && (1..=MAX_TOKEN_VALUE_BYTES).contains(&value.chars().count())
        {
            return Some(value);
        }
    }
    None
}

fn sanitize_percent_encoded_field(raw: &str) -> Option<String> {
    let decoded = percent_decode_utf8_lossy(raw);
    let filtered: String = decoded
        .chars()
        .filter(|ch| is_printable_char(*ch))
        .take(MAX_FIELD_CHARS)
        .collect();
    Some(filtered)
}

fn percent_decode_utf8_lossy(input: &str) -> String {
    let bytes = input.as_bytes();
    let mut out = Vec::with_capacity(bytes.len());
    let mut index = 0;
    while index < bytes.len() {
        if bytes[index] == b'%'
            && index + 2 < bytes.len()
            && let (Some(high), Some(low)) =
                (hex_nibble(bytes[index + 1]), hex_nibble(bytes[index + 2]))
        {
            out.push((high << 4) | low);
            index += 3;
            continue;
        }
        out.push(bytes[index]);
        index += 1;
    }
    String::from_utf8_lossy(&out).into_owned()
}

fn hex_nibble(byte: u8) -> Option<u8> {
    match byte {
        b'0'..=b'9' => Some(byte - b'0'),
        b'a'..=b'f' => Some(byte - b'a' + 10),
        b'A'..=b'F' => Some(byte - b'A' + 10),
        _ => None,
    }
}

fn is_printable_char(ch: char) -> bool {
    if ch == ' ' {
        return true;
    }
    if ch.is_control() || ch.is_whitespace() {
        return false;
    }
    !matches!(
        ch as u32,
        0x00ad
            | 0x0600..=0x0605
            | 0x061c
            | 0x06dd
            | 0x070f
            | 0x0890..=0x0891
            | 0x08e2
            | 0x180e
            | 0x200b..=0x200f
            | 0x202a..=0x202e
            | 0x2060..=0x2064
            | 0x2066..=0x206f
            | 0xfeff
            | 0xfff9..=0xfffb
            | 0xfffe..=0xffff
    )
}

fn detect_browser(agent: &str) -> Option<(&'static str, &str)> {
    if let Some(version) = find_prefixed_version(agent, &["Edg/", "EdgA/", "EdgiOS/"]) {
        return Some(("Edge", version));
    }
    if let Some(version) = find_prefixed_version(agent, &["OPR/"]) {
        return Some(("Opera", version));
    }
    if let Some(version) = find_prefixed_version(agent, &["Firefox/", "FxiOS/"]) {
        return Some(("Firefox", version));
    }
    if let Some(version) = find_prefixed_version(agent, &["Chrome/", "CriOS/"]) {
        return Some(("Chrome", version));
    }
    if let Some(version) = find_safari_version(agent) {
        return Some(("Safari", version));
    }
    None
}

fn find_prefixed_version<'a>(agent: &'a str, prefixes: &[&str]) -> Option<&'a str> {
    let mut best: Option<(usize, &'a str)> = None;
    for prefix in prefixes {
        let mut search_from = 0;
        while let Some(offset) = agent[search_from..].find(prefix) {
            let match_pos = search_from + offset;
            let start = match_pos + prefix.len();
            let version = take_digits_and_dots(&agent[start..]);
            if !version.is_empty() {
                if best.is_none_or(|(best_pos, _)| match_pos < best_pos) {
                    best = Some((match_pos, version));
                }
                break;
            }
            search_from = start;
        }
    }
    best.map(|(_, version)| version)
}

fn find_safari_version(agent: &str) -> Option<&str> {
    let mut search_from = 0;
    while let Some(offset) = agent[search_from..].find("Version/") {
        let start = search_from + offset + "Version/".len();
        let version = take_digits_and_dots(&agent[start..]);
        let after = start + version.len();
        if !version.is_empty() && agent[after..].contains("Safari/") {
            return Some(version);
        }
        search_from = start;
    }
    None
}

fn take_digits_and_dots(input: &str) -> &str {
    let end = input
        .as_bytes()
        .iter()
        .take_while(|byte| byte.is_ascii_digit() || **byte == b'.')
        .count();
    &input[..end]
}

fn detect_browser_platform(agent: &str) -> Option<&'static str> {
    if agent.contains("HarmonyOS") || agent.contains("OpenHarmony") {
        Some("HarmonyOS")
    } else if agent.contains("Android") {
        Some("Android")
    } else if agent.contains("iPhone") || agent.contains("iPad") {
        Some(if agent.contains("iPad") {
            "iPadOS"
        } else {
            "iOS"
        })
    } else if agent.contains("Windows") {
        Some("Windows")
    } else if agent.contains("Macintosh") || agent.contains("Mac OS X") {
        Some("macOS")
    } else if agent.contains("Linux") {
        Some("Linux")
    } else {
        None
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn harmony_metadata_uses_existing_mobile_binding_and_device_display_contract() {
        let agent = "BridgeMobile/0.1.0-experimental-HarmonyOS BridgeModel/HUAWEI%20Pura%2080 BridgeOS/6.0.1 BridgeBuild/1";
        assert!(is_mobile_client(agent));
        assert_eq!(
            serde_json::to_value(describe_device(agent)).unwrap(),
            json!({
                "kind": "app",
                "platform": "HarmonyOS",
                "model": "HUAWEI Pura 80",
                "osVersion": "6.0.1",
                "build": "1",
                "appVersion": "0.1.0-experimental",
            })
        );
        assert!(!is_mobile_client("BridgeMobile/0.1-HarmonyOSExtra"));
        assert!(!is_mobile_client("PrefixBridgeMobile/0.1-HarmonyOS"));
    }

    #[test]
    fn edge_is_not_mislabeled_as_chrome_and_frozen_macos_is_not_claimed_as_actual_version() {
        let info = describe_device(
            "Mozilla/5.0 (Macintosh; Intel Mac OS X 10_15_7) AppleWebKit/537.36 (KHTML, like Gecko) Chrome/158.0.0.0 Safari/537.36 Edg/158.0.0.0",
        );
        assert_eq!(
            serde_json::to_value(info).unwrap(),
            json!({
                "kind": "browser",
                "browser": "Edge",
                "browserVersion": "158.0.0.0",
                "platform": "macOS",
            })
        );
    }

    #[test]
    fn native_model_version_and_build_are_separate_from_legacy_protocol_marker() {
        assert_eq!(
            serde_json::to_value(describe_device("BridgeMobile/0.1-Android")).unwrap(),
            json!({
                "kind": "app",
                "platform": "Android",
            })
        );
        let info = describe_device(
            "BridgeMobile/2.2.2-preview.2026112307-iOS BridgeModel/iPhone18%2C3 BridgeOS/26.7.0 BridgeBuild/81",
        );
        assert_eq!(info.model.as_deref(), Some("iPhone18,3"));
        assert_eq!(
            info.app_version.as_deref(),
            Some("2.2.2-preview.2026112307")
        );
        assert_eq!(info.build.as_deref(), Some("81"));
        assert_eq!(info.os_version.as_deref(), Some("26.7.0"));
    }

    #[test]
    fn legacy_background_request_preserves_richer_device_details_without_cross_platform_bleed() {
        let initial = describe_device("BridgeMobile/0.1-Android");
        let rich = refresh_device(
            Some(&initial),
            "BridgeMobile/2.2.2-preview.4-Android BridgeModel/Google%20Pixel%207 BridgeOS/16 BridgeBuild/81",
        );
        assert_eq!(rich.model.as_deref(), Some("Google Pixel 7"));
        assert_eq!(rich.app_version.as_deref(), Some("2.2.2-preview.4"));

        // Legacy background UA on the same platform preserves known details.
        let after_legacy = refresh_device(Some(&rich), "BridgeMobile/0.1-Android");
        assert_eq!(after_legacy, rich);

        // Missing or browser UA on background fetch keeps the bound app record.
        let after_empty = refresh_device(Some(&rich), "");
        assert_eq!(after_empty, rich);

        // Different mobile platform replaces rather than merging incompatible fields.
        let switched = refresh_device(Some(&rich), "BridgeMobile/0.1-iOS");
        assert_eq!(switched.platform.as_deref(), Some("iOS"));
        assert_eq!(switched.model, None);
    }

    #[test]
    fn control_characters_and_unbounded_metadata_are_not_displayed() {
        let info = describe_device(
            "BridgeMobile/2.2.2-Android BridgeModel/Phone%0A%09%00Model BridgeBuild/81",
        );
        assert_eq!(info.model.as_deref(), Some("PhoneModel"));

        let unbounded = format!(
            "BridgeMobile/2.2.2-Android BridgeModel/{} BridgeBuild/81",
            "x".repeat(200)
        );
        assert_eq!(describe_device(&unbounded).model, None);

        let long_encoded = format!(
            "BridgeMobile/2.2.2-Android BridgeModel/{} BridgeBuild/81",
            "a".repeat(150)
        );
        assert_eq!(
            describe_device(&long_encoded)
                .model
                .as_deref()
                .map(str::len),
            Some(120)
        );
    }

    #[test]
    fn browser_and_platform_detection_cover_all_supported_families() {
        let ipad_safari = describe_device(
            "Mozilla/5.0 (iPad; CPU OS 18_2 like Mac OS X) Version/18.2 Mobile/15E148 Safari/604.1",
        );
        assert_eq!(ipad_safari.browser.as_deref(), Some("Safari"));
        assert_eq!(ipad_safari.browser_version.as_deref(), Some("18.2"));
        assert_eq!(ipad_safari.platform.as_deref(), Some("iPadOS"));

        let iphone_firefox = describe_device(
            "Mozilla/5.0 (iPhone; CPU iPhone OS 18_2 like Mac OS X) FxiOS/133.0 Mobile/15E148 Safari/605.1.15",
        );
        assert_eq!(iphone_firefox.browser.as_deref(), Some("Firefox"));
        assert_eq!(iphone_firefox.platform.as_deref(), Some("iOS"));

        let opera_windows = describe_device(
            "Mozilla/5.0 (Windows NT 10.0; Win64; x64) Chrome/130.0.0.0 Safari/537.36 OPR/115.0.0.0",
        );
        assert_eq!(opera_windows.browser.as_deref(), Some("Opera"));
        assert_eq!(opera_windows.browser_version.as_deref(), Some("115.0.0.0"));
        assert_eq!(opera_windows.platform.as_deref(), Some("Windows"));

        let harmony_web = describe_device("Mozilla/5.0 (Phone; OpenHarmony 5.0) Chrome/114.0.0.0");
        assert_eq!(harmony_web.platform.as_deref(), Some("HarmonyOS"));
        assert_eq!(harmony_web.browser.as_deref(), Some("Chrome"));

        let linux_firefox = describe_device(
            "Mozilla/5.0 (X11; Linux x86_64; rv:133.0) Gecko/20100101 Firefox/133.0",
        );
        assert_eq!(linux_firefox.platform.as_deref(), Some("Linux"));
        assert_eq!(linux_firefox.browser.as_deref(), Some("Firefox"));
    }

    #[test]
    fn device_name_validation_trims_and_rejects_controls_or_overlong_names() {
        assert_eq!(validate_device_name(" 工作手机 ").unwrap(), "工作手机");
        assert_eq!(validate_device_name("").unwrap(), "");
        assert!(validate_device_name(&"x".repeat(81)).is_err());
        assert!(validate_device_name("Phone\nInjected").is_err());
        assert!(validate_device_name("Phone\tInjected").is_err());
        assert!(validate_device_name("Phone\0Injected").is_err());
    }
}
