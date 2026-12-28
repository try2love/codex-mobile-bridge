use super::http_fixtures::{
    start_binding_recovery_server, start_cloud_server, start_download_server, start_event_server,
    start_reachability_server,
};
use super::{
    PlistValue, capture_stdout, no_extra_args, normalize_newlines, path_arg, plist_xml, read_text,
    replace_first, run_command, slice_between, slice_between_first, work_dir, write_text,
};
use anyhow::{Context, Result, bail};
use serde_json::Value;
use std::collections::BTreeMap;
use std::env;
use std::fs;
use std::path::{Path, PathBuf};
use std::time::Duration;
use uuid::Uuid;

const BINDING_RECOVERY_0: &str = include_str!("swift/binding-recovery-0.swift.inc");
const BINDING_RECOVERY_1: &str = include_str!("swift/binding-recovery-1.swift.inc");
const CLOUD_HOME_0: &str = include_str!("swift/cloud-home-0.swift.inc");
const CLOUD_NETWORK_0: &str = include_str!("swift/cloud-network-0.swift.inc");
const CLOUD_NETWORK_1: &str = include_str!("swift/cloud-network-1.swift.inc");
const CLOUD_0: &str = include_str!("swift/cloud-0.swift.inc");
const CLOUD_1: &str = include_str!("swift/cloud-1.swift.inc");
const DOWNLOADS_0: &str = include_str!("swift/downloads-0.swift.inc");
const EVENTS_0: &str = include_str!("swift/events-0.swift.inc");
const EVENTS_1: &str = include_str!("swift/events-1.swift.inc");
const EVENTS_2: &str = include_str!("swift/events-2.swift.inc");
const EVENTS_3: &str = include_str!("swift/events-3.swift.inc");
const EVENTS_4: &str = include_str!("swift/events-4.swift.inc");
const MERMAID_NAVIGATION_0: &str = include_str!("swift/mermaid-navigation-0.swift.inc");
const MERMAID_NAVIGATION_1: &str = include_str!("swift/mermaid-navigation-1.swift.inc");
const NATIVE_NAVIGATION_0: &str = include_str!("swift/native-navigation-0.swift.inc");
const NATIVE_NAVIGATION_1: &str = include_str!("swift/native-navigation-1.swift.inc");
const NOTIFICATION_ROUTING_0: &str = include_str!("swift/notification-routing-0.swift.inc");
const NOTIFICATION_ROUTING_1: &str = include_str!("swift/notification-routing-1.swift.inc");
const NOTIFICATION_SOURCE_0: &str = include_str!("swift/notification-source-0.swift.inc");
const NOTIFICATION_SOURCE_1: &str = include_str!("swift/notification-source-1.swift.inc");
const NOTIFICATION_SOURCES_0: &str = include_str!("swift/notification-sources-0.swift.inc");
const REACHABILITY_0: &str = include_str!("swift/reachability-0.swift.inc");

pub fn run_binding_recovery(root: &Path, args: &[String]) -> Result<()> {
    no_extra_args("binding-recovery", args)?;
    let work = work_dir(root, ".tmp/ios-binding-tests", false)?;
    let (mut server, state) = start_binding_recovery_server()?;
    let result = (|| {
        let main = generate_binding_recovery(root)?;
        let main_path = work.join("main.swift");
        let binary = work.join("binding-tests");
        write_text(&main_path, &main)?;
        run_command(
            "xcrun",
            &[
                "swiftc".into(),
                "-module-cache-path".into(),
                path_arg(&work.join("cache")),
                path_arg(&root.join("mobile/tests/DirectGatewayFixture.swift")),
                path_arg(&root.join("mobile/ios/BridgePreview/GatewayURL.swift")),
                path_arg(&main_path),
                "-o".into(),
                path_arg(&binary),
            ],
            None,
            None,
            None,
        )?;
        run_command(
            &path_arg(&binary),
            &[server.base_url()],
            None,
            None,
            Some(Duration::from_secs(30)),
        )?;
        state.check()
    })();
    server.shutdown();
    result
}

pub fn generate_binding_recovery(root: &Path) -> Result<String> {
    let source = read_text(&root.join("mobile/ios/BridgePreview/App.swift"))?;
    let binding = slice_between_first(
        &source,
        "enum DeviceBinding",
        "final class BridgeNavigationController",
    )?;
    let redirect = slice_between_first(&source, "final class NoRedirect:", "// Foreground-only")?;
    Ok(format!(
        "{BINDING_RECOVERY_0}{binding}\n{redirect}{BINDING_RECOVERY_1}"
    ))
}

#[derive(Debug, PartialEq, Eq)]
pub struct ChannelBindingArgs {
    pub device: String,
    pub compile_only: bool,
    pub focus: String,
}

pub fn parse_channel_binding_args(args: &[String]) -> Result<ChannelBindingArgs> {
    let mut device = "FEB717DB-8605-4A29-B8C7-AB1CD574CEB4".to_string();
    let mut compile_only = false;
    let mut focus = "full".to_string();
    let mut index = 0;
    while index < args.len() {
        let arg = &args[index];
        if arg == "--compile-only" {
            compile_only = true;
            index += 1;
        } else if arg == "--device" {
            index += 1;
            device = args
                .get(index)
                .context("--device requires a simulator UDID")?
                .clone();
            index += 1;
        } else if let Some(value) = arg.strip_prefix("--device=") {
            device = value.to_string();
            index += 1;
        } else if arg == "--focus" {
            index += 1;
            focus = args.get(index).context("--focus requires a value")?.clone();
            index += 1;
        } else if let Some(value) = arg.strip_prefix("--focus=") {
            focus = value.to_string();
            index += 1;
        } else {
            bail!("unrecognized channel-binding argument {arg}");
        }
    }
    if !matches!(
        focus.as_str(),
        "full" | "remaining" | "seed-diagnostic" | "concurrent" | "ownership"
    ) {
        bail!("invalid --focus {focus:?}");
    }
    Ok(ChannelBindingArgs {
        device,
        compile_only,
        focus,
    })
}

pub fn run_channel_binding(root: &Path, args: &[String]) -> Result<()> {
    let options = parse_channel_binding_args(args)?;
    let work = work_dir(root, ".tmp/ios-channel-binding-tests", false)?;
    let generated_source = generate_channel_binding(root)?;
    let generated = work.join("GeneratedChannelBindingTests.swift");
    write_text(&generated, &generated_source)?;
    let app = work.join("ChannelBindingTests.app");
    fs::create_dir_all(&app).with_context(|| format!("create {}", app.display()))?;
    let bundle = "io.github.try2love.fixture.channel-binding";
    let run_id = Uuid::new_v4().to_string();
    let plist = plist_xml(&[
        ("CFBundleExecutable", PlistValue::Str("ChannelBindingTests")),
        ("CFBundleIdentifier", PlistValue::Str(bundle)),
        ("CFBundleName", PlistValue::Str("Channel Binding Fixture")),
        ("CFBundlePackageType", PlistValue::Str("APPL")),
        ("CFBundleShortVersionString", PlistValue::Str("1.0")),
        (
            "CFBundleSupportedPlatforms",
            PlistValue::Strs(&["iPhoneSimulator"]),
        ),
        ("CFBundleVersion", PlistValue::Str("1")),
        ("LSRequiresIPhoneOS", PlistValue::Bool(true)),
        ("MinimumOSVersion", PlistValue::Str("17.0")),
        ("UIDeviceFamily", PlistValue::Ints(&[1, 2])),
    ]);
    write_text(&app.join("Info.plist"), &plist)?;
    let sdk = capture_stdout(
        "xcrun",
        &[
            "--sdk".into(),
            "iphonesimulator".into(),
            "--show-sdk-path".into(),
        ],
        None,
    )?
    .trim()
    .to_string();
    run_command(
        "xcrun",
        &[
            "--sdk".into(),
            "iphonesimulator".into(),
            "swiftc".into(),
            "-swift-version".into(),
            "5".into(),
            "-parse-as-library".into(),
            "-target".into(),
            "arm64-apple-ios17.0-simulator".into(),
            "-sdk".into(),
            sdk,
            "-module-cache-path".into(),
            path_arg(&work.join("swift-cache")),
            path_arg(&root.join("mobile/tests/DirectGatewayFixture.swift")),
            path_arg(&root.join("mobile/ios/BridgePreview/GatewayURL.swift")),
            path_arg(&root.join("mobile/ios/BridgePreview/ConnectionDiscovery.swift")),
            path_arg(&root.join("mobile/ios/BridgePreview/OfflineArchive.swift")),
            path_arg(&generated),
            "-o".into(),
            path_arg(&app.join("ChannelBindingTests")),
        ],
        None,
        None,
        Some(Duration::from_secs(60)),
    )?;
    if options.compile_only {
        println!("compiled real WKHTTPCookieStore handoff fixture");
        return Ok(());
    }
    let devices_raw = capture_stdout(
        "xcrun",
        &[
            "simctl".into(),
            "list".into(),
            "devices".into(),
            "available".into(),
            "-j".into(),
        ],
        None,
    )?;
    let devices: Value =
        serde_json::from_str(&devices_raw).context("parse simctl available devices JSON")?;
    let selected = devices
        .get("devices")
        .and_then(Value::as_object)
        .and_then(|groups| {
            groups
                .values()
                .filter_map(Value::as_array)
                .flatten()
                .find(|entry| entry.get("udid").and_then(Value::as_str) == Some(&options.device))
        })
        .context("Requested installed simulator is unavailable")?;
    let booted = selected.get("state").and_then(Value::as_str) == Some("Booted");
    let run_result = (|| -> Result<()> {
        if !booted {
            run_command(
                "xcrun",
                &["simctl".into(), "boot".into(), options.device.clone()],
                None,
                None,
                None,
            )?;
            run_command(
                "xcrun",
                &[
                    "simctl".into(),
                    "bootstatus".into(),
                    options.device.clone(),
                    "-b".into(),
                ],
                None,
                None,
                Some(Duration::from_secs(60)),
            )?;
        }
        run_command(
            "xcrun",
            &[
                "simctl".into(),
                "install".into(),
                options.device.clone(),
                path_arg(&app),
            ],
            None,
            None,
            Some(Duration::from_secs(30)),
        )?;
        let mut child_env = BTreeMap::new();
        child_env.insert(
            "SIMCTL_CHILD_CHANNEL_BINDING_FOCUS".to_string(),
            options.focus.clone(),
        );
        child_env.insert(
            "SIMCTL_CHILD_CHANNEL_BINDING_RUN_ID".to_string(),
            run_id.clone(),
        );
        run_command(
            "xcrun",
            &[
                "simctl".into(),
                "launch".into(),
                "--console-pty".into(),
                options.device.clone(),
                bundle.into(),
            ],
            None,
            Some(&child_env),
            Some(Duration::from_secs(60)),
        )?;
        let container = PathBuf::from(
            capture_stdout(
                "xcrun",
                &[
                    "simctl".into(),
                    "get_app_container".into(),
                    options.device.clone(),
                    bundle.into(),
                    "data".into(),
                ],
                None,
            )?
            .trim(),
        );
        let receipt_raw = read_text(&container.join("Documents/result.json"))?;
        let receipt: Value =
            serde_json::from_str(&receipt_raw).context("parse simulator fixture receipt")?;
        if receipt.get("runId").and_then(Value::as_str) != Some(run_id.as_str())
            || receipt.get("focus").and_then(Value::as_str) != Some(options.focus.as_str())
        {
            bail!("Fixture receipt is not from this invocation");
        }
        write_text(
            &work.join("result.json"),
            &serde_json::to_string_pretty(&receipt)?,
        )?;
        println!("{}", serde_json::to_string(&receipt)?);
        if receipt.get("status").and_then(Value::as_str) != Some("passed") {
            bail!("simulator channel binding fixture reported non-passed status");
        }
        Ok(())
    })();
    if !booted {
        let shutdown = run_command(
            "xcrun",
            &["simctl".into(), "shutdown".into(), options.device],
            None,
            None,
            Some(Duration::from_secs(30)),
        );
        if run_result.is_ok() {
            shutdown?;
        }
    }
    run_result
}

pub fn generate_channel_binding(root: &Path) -> Result<String> {
    let source = read_text(&root.join("mobile/ios/BridgePreview/App.swift"))?;
    let mut template = read_text(&root.join("mobile/tests/ChannelBindingTests.swift"))?;
    for (marker, start, end) in [
        (
            "MAIN_COMMIT",
            "    func webView(_ webView: WKWebView, didCommit navigation:",
            "    func webView(_ webView: WKWebView, didFinish navigation:",
        ),
        (
            "COOKIE_SELECTION",
            "    private func cookieName(",
            "    private let page =",
        ),
        (
            "GATEWAY_IDENTITY",
            "    private func gatewayIdentity(",
            "    private func enrollChannels(",
        ),
        (
            "MOVE_CHANNEL_AND_PEER",
            "    private func moveChannel(",
            "    private var routeScript=",
        ),
    ] {
        let extracted = slice_between(&source, start, end)?.trim_end();
        template = template.replace(&format!("    // PRODUCTION_{marker}"), extracted);
    }
    Ok(template)
}

pub fn run_cloud_home(root: &Path, args: &[String]) -> Result<()> {
    no_extra_args("cloud-home", args)?;
    let work = work_dir(root, ".tmp/ios-cloud-home-tests", true)?;
    let fixture = generate_cloud_home(root)?;
    let main_path = work.join("main.swift");
    let binary = work.join("cloud-home-tests");
    write_text(&main_path, &fixture)?;
    run_command(
        "xcrun",
        &[
            "swiftc".into(),
            "-module-cache-path".into(),
            path_arg(&work.join("module-cache")),
            path_arg(&root.join("mobile/ios/BridgePreview/GatewayURL.swift")),
            path_arg(&root.join("mobile/ios/BridgePreview/DshMobileURL.swift")),
            path_arg(&main_path),
            "-o".into(),
            path_arg(&binary),
        ],
        None,
        None,
        None,
    )?;
    run_command(
        &path_arg(&binary),
        &[],
        None,
        None,
        Some(Duration::from_secs(10)),
    )
}

pub fn generate_cloud_home(root: &Path) -> Result<String> {
    let app = read_text(&root.join("mobile/ios/BridgePreview/App.swift"))?;
    let account = read_text(&root.join("mobile/ios/BridgePreview/CloudAccount.swift"))?;
    let dsh = read_text(&root.join("mobile/ios/BridgePreview/DshMobile.swift"))?;
    let cloud = slice_between(
        &account,
        "struct CloudConnection {",
        "final class CloudLoginForm:",
    )?;
    let migration = slice_between(
        &app,
        "    private var saved: [String]",
        "    override func viewDidLoad()",
    )?;
    let recent = slice_between(
        &app,
        "    private var pendingRecentConnection:",
        "    private func renderHomeComputers()",
    )?;
    let routing = slice_between(
        &app,
        "    func openNotification(",
        "    private func binding(",
    )?;
    let gate = slice_between(
        &app,
        "        if webView === web, response.isForMainFrame {\n            recentDocumentFailed",
        "        let recover = webView",
    )?;
    let retry = slice_between(
        &app,
        "    private func enterCloud(",
        "    private var web: WKWebView?",
    )?
    .replace("private func", "func");
    let dsh_navigation = slice_between(
        &dsh,
        "    func webView(_ webView: WKWebView, decidePolicyFor response:",
        "    func webView(_ webView: WKWebView, decidePolicyFor action:",
    )?;
    let document_start_fn = slice_between(
        &app,
        "    func webView(_ webView: WKWebView, didStartProvisionalNavigation",
        "    func webView(_ webView: WKWebView, didCommit",
    )?;
    let (_, after_brace) = document_start_fn
        .split_once('{')
        .context("didStartProvisionalNavigation missing opening brace")?;
    let (document_start, _) = after_brace
        .rsplit_once('}')
        .context("didStartProvisionalNavigation missing closing brace")?;
    let recent_migration = slice_between(
        &app,
        "                for prefix in [\"last-opened:\", \"recent-connected:\"]",
        "                self.connect(target, address: next);",
    )?;
    let card_action = slice_between(
        &app,
        "        let open: () -> Void = { [weak self] in self?.cloudTask",
        "        let title = homeTextButton(name, action: open)",
    )?;
    Ok(CLOUD_HOME_0
        .replace("GATE", gate)
        .replace("RECENT_MIGRATION", recent_migration)
        .replace("MIGRATION", migration)
        .replace("RECENT", recent)
        .replace("ROUTING", routing)
        .replace("CLOUD", cloud)
        .replace("DSH_NAVIGATION", dsh_navigation)
        .replace("DOCUMENT_START", document_start)
        .replace("CARD_ACTION", card_action)
        .replace("RETRY", &retry))
}

#[derive(Debug, Default, PartialEq, Eq)]
pub struct CloudNetworkArgs {
    pub baseline_ref: Option<String>,
    pub generate_only: bool,
}

pub fn parse_cloud_network_args(args: &[String]) -> Result<CloudNetworkArgs> {
    let mut parsed = CloudNetworkArgs::default();
    let mut index = 0;
    while index < args.len() {
        let arg = &args[index];
        if arg == "--generate-only" {
            parsed.generate_only = true;
            index += 1;
        } else if arg == "--baseline-ref" {
            index += 1;
            parsed.baseline_ref = Some(
                args.get(index)
                    .context("--baseline-ref requires a git ref")?
                    .clone(),
            );
            index += 1;
        } else if let Some(value) = arg.strip_prefix("--baseline-ref=") {
            parsed.baseline_ref = Some(value.to_string());
            index += 1;
        } else {
            bail!("unrecognized cloud-network argument {arg}");
        }
    }
    Ok(parsed)
}

pub fn run_cloud_network(root: &Path, args: &[String]) -> Result<()> {
    let options = parse_cloud_network_args(args)?;
    let work = work_dir(root, ".tmp/ios-cloud-network-tests", true)?;
    let (fixture_text, policy) = generate_cloud_network(root, options.baseline_ref.as_deref())?;
    let fixture_name = if options.baseline_ref.is_some() {
        "Baseline.swift"
    } else {
        "CloudNetworkFixture.swift"
    };
    let fixture = work.join(fixture_name);
    write_text(&fixture, &fixture_text)?;
    if options.generate_only {
        println!("{}", fixture.display());
        return Ok(());
    }
    let adapter = work.join("NetworkAdapter.swift");
    write_text(&adapter, &format!("import Network\n{policy}"))?;
    run_command(
        "xcrun",
        &["swiftc".into(), "-typecheck".into(), path_arg(&adapter)],
        None,
        None,
        None,
    )?;
    let binary = work.join(if options.baseline_ref.is_some() {
        "baseline"
    } else {
        "cloud-network-tests"
    });
    run_command(
        "xcrun",
        &[
            "swiftc".into(),
            path_arg(&fixture),
            "-o".into(),
            path_arg(&binary),
        ],
        None,
        None,
        None,
    )?;
    run_command(&path_arg(&binary), &[], None, None, None)
}

pub fn generate_cloud_network(root: &Path, baseline_ref: Option<&str>) -> Result<(String, String)> {
    let source = read_text(&root.join("mobile/ios/BridgePreview/App.swift"))?;
    let account = read_text(&root.join("mobile/ios/BridgePreview/CloudAccount.swift"))?;
    let policy = slice_between_first(
        &account,
        "struct CloudNetworkPath:",
        "// The stable archive identity",
    )?
    .to_string();
    let (method, path_type) = if let Some(git_ref) = baseline_ref {
        let old = normalize_newlines(&capture_stdout(
            "git",
            &[
                "show".into(),
                format!("{git_ref}:mobile/ios/BridgePreview/App.swift"),
            ],
            Some(root),
        )?);
        let (_, tail) = old
            .split_once("monitor.pathUpdateHandler = { [weak self, weak monitor] path in\n")
            .context("baseline App.swift missing pathUpdateHandler")?;
        let (body, _) = tail
            .split_once("\n        }\n        monitor.start")
            .context("baseline App.swift missing monitor.start")?;
        let body = body.replace(
            "guard let self, self.channelMonitor === monitor else { return }",
            "guard self.channelMonitor === monitor else { return }",
        );
        (
            format!(
                "func receiveNetworkPath(_ path: NWPath, monitor: NWPathMonitor, first: Bool) {{\n{body}\n}}"
            ),
            "NWPath",
        )
    } else {
        let start = source
            .find("    private func receiveNetworkPath(")
            .context("missing receiveNetworkPath in App.swift")?;
        let tail = &source[start..];
        let next_private = tail[10..]
            .find("\n    private ")
            .map(|delta| 10 + delta)
            .context("missing declaration after receiveNetworkPath")?;
        (
            replace_first(&tail[..next_private], "private func", "func"),
            "CloudNetworkPath",
        )
    };
    let fixture = format!(
        "{}{}{}",
        CLOUD_NETWORK_0
            .replace("PATH_TYPE", path_type)
            .replace("    METHOD", &method),
        policy,
        CLOUD_NETWORK_1
    );
    Ok((fixture, policy))
}

pub fn run_cloud(root: &Path, args: &[String]) -> Result<()> {
    no_extra_args("cloud", args)?;
    let work = work_dir(root, ".tmp/ios-cloud-tests", true)?;
    let (mut server, state) = start_cloud_server()?;
    let fixture = generate_cloud(root)?;
    let fixture_path = work.join("CloudFixture.swift");
    write_text(&fixture_path, &fixture)?;
    let result = (|| {
        let binary = work.join("cloud-tests");
        run_command(
            "xcrun",
            &[
                "swiftc".into(),
                "-module-cache-path".into(),
                path_arg(&work.join("module-cache")),
                path_arg(&root.join("mobile/tests/DirectGatewayFixture.swift")),
                path_arg(&root.join("mobile/ios/BridgePreview/GatewayURL.swift")),
                path_arg(&root.join("mobile/ios/BridgePreview/ConnectionDiscovery.swift")),
                path_arg(&root.join("mobile/ios/BridgePreview/DownloadManager.swift")),
                path_arg(&root.join("mobile/ios/BridgePreview/OfflineArchive.swift")),
                path_arg(&fixture_path),
                path_arg(&root.join("mobile/tests/CloudConnectionTests.swift")),
                "-o".into(),
                path_arg(&binary),
            ],
            None,
            None,
            None,
        )?;
        let base_url = server.base_url();
        run_command(
            &path_arg(&binary),
            &[base_url.clone(), path_arg(&work)],
            None,
            None,
            Some(Duration::from_secs(30)),
        )?;
        state.verify(&base_url)?;
        println!(
            "PASS cloud native requests and three streamed chunks use only the current loopback grant; redirects carry no authority"
        );
        Ok(())
    })();
    server.shutdown();
    result
}

pub fn generate_cloud(root: &Path) -> Result<String> {
    let source = read_text(&root.join("mobile/ios/BridgePreview/App.swift"))?;
    let account = read_text(&root.join("mobile/ios/BridgePreview/CloudAccount.swift"))?;
    let cloud = slice_between_first(
        &account,
        "struct CloudConnection {",
        "final class CloudLoginForm:",
    )?;
    let redirect = slice_between(&source, "final class NoRedirect:", "// Foreground-only")?;
    let mut methods = String::new();
    methods.push_str(slice_between(
        &source,
        "    private func fetchCloud(",
        "    private func sheet(",
    )?);
    methods.push_str(slice_between(
        &source,
        "    private func retireCloud()",
        "    private func restoreCloud()",
    )?);
    methods.push_str(slice_between(
        &source,
        "    private func offlineGateway(",
        "    private func cloudAction(",
    )?);
    let methods = methods.replace("private func", "func");
    let identity = slice_between(
        &source,
        "enum MobileClientIdentity {",
        "enum DeviceBinding {",
    )?;
    Ok(format!(
        "{CLOUD_0}{identity}{cloud}{redirect}{CLOUD_1}{methods}}}\n"
    ))
}

pub fn run_display_storage(root: &Path, args: &[String]) -> Result<()> {
    no_extra_args("display-storage", args)?;
    let work = work_dir(root, ".tmp/ios-display-storage-tests", true)?;
    let binary = work.join("display-storage-tests");
    run_command(
        "xcrun",
        &[
            "swiftc".into(),
            "-module-cache-path".into(),
            path_arg(&work.join("cache")),
            path_arg(&root.join("mobile/ios/BridgePreview/AppStorage.swift")),
            path_arg(&root.join("mobile/ios/BridgePreview/DisplayStorage.swift")),
            path_arg(&root.join("mobile/tests/DisplayStorageTests.swift")),
            "-o".into(),
            path_arg(&binary),
        ],
        None,
        None,
        None,
    )?;
    let fixture = tempfile::Builder::new()
        .prefix("fixture-")
        .tempdir_in(&work)
        .with_context(|| format!("create temporary fixture under {}", work.display()))?;
    run_command(
        &path_arg(&binary),
        &[path_arg(fixture.path())],
        None,
        None,
        None,
    )
}

pub fn run_downloads(root: &Path, args: &[String]) -> Result<()> {
    no_extra_args("downloads", args)?;
    let work = work_dir(root, ".tmp/download-tests", true)?;
    let scratch = work.join("files");
    fs::create_dir_all(&scratch).with_context(|| format!("create {}", scratch.display()))?;
    let controller = generate_downloads(root)?;
    let controller_path = work.join("CloudCredentialController.swift");
    write_text(&controller_path, &controller)?;
    let (mut server, state) = start_download_server()?;
    let result = (|| {
        let binary = work.join("download-tests");
        run_command(
            "xcrun",
            &[
                "swiftc".into(),
                "-module-cache-path".into(),
                path_arg(&work.join("module-cache")),
                path_arg(&root.join("mobile/tests/DirectGatewayFixture.swift")),
                path_arg(&root.join("mobile/ios/BridgePreview/GatewayURL.swift")),
                path_arg(&root.join("mobile/ios/BridgePreview/DownloadManager.swift")),
                path_arg(&root.join("mobile/tests/DownloadManagerTests.swift")),
                path_arg(&controller_path),
                "-o".into(),
                path_arg(&binary),
            ],
            None,
            None,
            None,
        )?;
        run_command(
            &path_arg(&binary),
            &[server.base_url(), path_arg(&scratch)],
            None,
            None,
            Some(Duration::from_secs(60)),
        )?;
        state.verify()?;
        println!("HTTP request range, refreshed credentials, UA and redirect assertions passed");
        Ok(())
    })();
    state.print_timings();
    server.shutdown();
    result
}

pub fn generate_downloads(root: &Path) -> Result<String> {
    let app_source = read_text(&root.join("mobile/ios/BridgePreview/App.swift"))?;
    let credential_adapter = slice_between(
        &app_source,
        "        manager.authorizationHeaders = { [weak self] address,",
        "        return manager",
    )?;
    let cookie_policy = slice_between(
        &app_source,
        "    private func cookieName(",
        "    private let page =",
    )?;
    let account_source = read_text(&root.join("mobile/ios/BridgePreview/CloudAccount.swift"))?;
    let cloud_type = slice_between_first(
        &account_source,
        "struct CloudConnection {",
        "final class CloudLoginForm:",
    )?;
    let remove_offset = app_source
        .find("    private func finishRemoveConnection(")
        .context("missing finishRemoveConnection")?;
    let cookie_cleanup = slice_between(
        &app_source[remove_offset..],
        "            WKWebsiteDataStore.default().httpCookieStore.getAllCookies { cookies in",
        "            if self.origin == target",
    )?;
    Ok(DOWNLOADS_0
        .replace("CLOUD_TYPE", cloud_type)
        .replace("COOKIE_POLICY", cookie_policy)
        .replace("COOKIE_CLEANUP", cookie_cleanup)
        .replace("CREDENTIAL_ADAPTER", credential_adapter))
}

pub fn run_events(root: &Path, args: &[String]) -> Result<()> {
    no_extra_args("events", args)?;
    let work = work_dir(root, ".tmp/ios-events-tests", true)?;
    let cloud_only = env::var("BRIDGE_IOS_CLOUD_ONLY").ok().as_deref() == Some("1");
    let main_source = generate_events(root, cloud_only)?;
    let main_path = work.join("main.swift");
    write_text(&main_path, &main_source)?;
    let mut servers = Vec::with_capacity(3);
    let mut states = Vec::with_capacity(3);
    for _ in 0..3 {
        let (server, state) = start_event_server()?;
        servers.push(server);
        states.push(state);
    }
    let urls: Vec<String> = servers.iter().map(|server| server.base_url()).collect();
    let result = (|| {
        let binary = work.join("events-tests");
        run_command(
            "xcrun",
            &[
                "swiftc".into(),
                "-module-cache-path".into(),
                path_arg(&work.join("cache")),
                path_arg(&root.join("mobile/tests/DirectGatewayFixture.swift")),
                path_arg(&root.join("mobile/ios/BridgePreview/GatewayURL.swift")),
                path_arg(&root.join("mobile/ios/BridgePreview/TaskActivity.swift")),
                path_arg(&main_path),
                "-o".into(),
                path_arg(&binary),
            ],
            None,
            None,
            None,
        )?;
        run_command(
            &path_arg(&binary),
            &urls,
            None,
            None,
            Some(Duration::from_secs(60)),
        )?;
        for (state, base_url) in states.iter().zip(urls.iter()) {
            state.verify(base_url)?;
        }
        Ok(())
    })();
    let snapshots: Vec<Vec<Value>> = states
        .iter()
        .map(|state| state.requests_snapshot())
        .collect();
    let _ = write_text(
        &work.join("requests.json"),
        &serde_json::to_string_pretty(&snapshots).unwrap_or_else(|_| "[]".to_string()),
    );
    for mut server in servers {
        server.shutdown();
    }
    result
}

fn channel_selection(root: &Path) -> Result<String> {
    let source = read_text(&root.join("mobile/ios/BridgePreview/ConnectionDiscovery.swift"))?;
    let selection =
        slice_between_first(&source, "enum GatewayChannels {", "    static func vault(")?;
    Ok(format!("{selection}}}"))
}

pub fn generate_events(root: &Path, cloud_only: bool) -> Result<String> {
    let source = read_text(&root.join("mobile/ios/BridgePreview/App.swift"))?;
    let fetch = slice_between(
        &source,
        "    private static func offlineHTTPRejection(",
        "    private func sheet(",
    )?;
    let sync = slice_between(
        &source,
        "    @objc private func active()",
        "    private func sourceSwitch(",
    )?
    .replace(
        "computerNotifications[address]?.arrangedSubviews.forEach { $0.removeFromSuperview() }",
        "computerNotifications[address]?.isHidden = true",
    );
    let redirect = slice_between(&source, "final class NoRedirect:", "// Foreground-only")?;
    let mut platform = String::from(EVENTS_0);
    platform.push_str(
        "\nfinal class UILabel { var text: String?; var isHidden = false; var alpha = 1.0 }\n",
    );
    platform.push_str(slice_between(
        &source,
        "enum ComputerNotificationSummary {",
        "enum MobileStrings {",
    )?);
    let cloud_source = read_text(&root.join("mobile/ios/BridgePreview/CloudAccount.swift"))?;
    platform.push_str(slice_between_first(
        &cloud_source,
        "struct CloudConnection {",
        "final class CloudLoginForm:",
    )?);

    platform.push('\n');
    platform.push_str(&channel_selection(root)?);
    platform.push('\n');
    let mut fields = String::from(EVENTS_1);
    if source.contains("private var pollGeneration") {
        fields.push_str(
            "    var pollGeneration = 0\n    var pollTasks: [String: URLSessionDataTask] = [:]\n",
        );
    }
    fields.push_str(
        &slice_between(
            &source,
            "    private var cloudNotificationConnections:",
            "    private var cloudArchives:",
        )?
        .replace("private func knownConnection(", "func knownConnection("),
    );
    fields.push_str(slice_between(
        &source,
        "    private func channelRecord(",
        "    private var lastChannelProbe",
    )?);
    fields.push_str(slice_between(
        &source,
        "    private func preferenceKey(",
        "    private func addresses(",
    )?);
    fields.push_str(slice_between(
        &source,
        "    private let redirect = NoRedirect()",
        "    override func viewDidLoad()",
    )?);
    fields.push_str(
        &slice_between(
            &source,
            "    private func cookieName(",
            "    private let page = UIStackView()",
        )?
        .replace("private func", "func"),
    );
    fields.push_str(slice_between(
        &source,
        "    private func binding(",
        "    private func openDirect(",
    )?);

    let push = slice_between(
        &source,
        "    private var pushAddress:",
        "    private func testNotification()",
    )?;
    let mut runner = read_text(&root.join("mobile/tests/MobileEventTests.swift"))?;
    if cloud_only {
        let head_end = runner
            .find("controller.origin = first")
            .context("missing controller.origin = first in MobileEventTests.swift")?;
        let cloud_start = runner
            .find("// Cloud-only foreground reception")
            .context("missing cloud-only marker in MobileEventTests.swift")?;
        runner = format!("{}{}", &runner[..head_end], &runner[cloud_start..]);
    }
    let clear_inbox = slice_between(
        &source,
        "    private func clearInbox(",
        "    @objc private func inbox()",
    )?;
    Ok(format!(
        "{platform}{redirect}{fields}{fetch}{sync}{clear_inbox}{EVENTS_3}{push}{EVENTS_2}\n@MainActor func runFixtures() {{\n{runner}{EVENTS_4}"
    ))
}

pub fn run_mermaid_navigation(root: &Path, args: &[String]) -> Result<()> {
    no_extra_args("mermaid-navigation", args)?;
    let work = work_dir(root, ".tmp/ios-mermaid-navigation-tests", false)?;
    let fixture = generate_mermaid_navigation(root)?;
    let main_path = work.join("main.swift");
    let binary = work.join("mermaid-navigation");
    write_text(&main_path, &fixture)?;
    run_command(
        "xcrun",
        &[
            "swiftc".into(),
            "-module-cache-path".into(),
            path_arg(&work.join("cache")),
            path_arg(&main_path),
            "-o".into(),
            path_arg(&binary),
        ],
        None,
        None,
        None,
    )?;
    run_command(&path_arg(&binary), &[], None, None, None)
}

pub fn generate_mermaid_navigation(root: &Path) -> Result<String> {
    let source = read_text(&root.join("mobile/ios/BridgePreview/App.swift"))?;
    let policy = slice_between_first(
        &source,
        "    func webView(_ webView: WKWebView, decidePolicyFor action:",
        "    func webView(_ webView: WKWebView, didFinish navigation:",
    )?;
    let subframe = slice_between_first(
        policy,
        "        if action.targetFrame?.isMainFrame == false {",
        "        if action.targetFrame?.isMainFrame == true,",
    )?;
    if !subframe.contains("decisionHandler(isIsolatedShell(url) ? .allow : .cancel); return") {
        bail!("subframe navigation policy no longer gates isolated shells");
    }
    let subframe_offset = policy
        .find("        if action.targetFrame?.isMainFrame == false {")
        .unwrap();
    let after_subframe = &policy[subframe_offset + subframe.len()..];
    if !after_subframe.contains("if isIsolatedShell(url) { decisionHandler(.cancel); return }") {
        bail!("main-frame navigation policy no longer rejects isolated shells");
    }
    let method = slice_between(
        &source,
        "    private func isIsolatedShell(_ url: URL) -> Bool {",
        "    private func downloadArtifact(",
    )?;
    Ok(format!(
        "{MERMAID_NAVIGATION_0}{method}{MERMAID_NAVIGATION_1}"
    ))
}

pub fn run_native_navigation(root: &Path, args: &[String]) -> Result<()> {
    no_extra_args("native-navigation", args)?;
    let work = work_dir(root, ".tmp/ios-native-navigation-tests", true)?;
    let fixture = generate_native_navigation(root)?;
    let main_path = work.join("main.swift");
    let binary = work.join("native-navigation");
    write_text(&main_path, &fixture)?;
    run_command(
        "xcrun",
        &[
            "swiftc".into(),
            "-module-cache-path".into(),
            path_arg(&work.join("cache")),
            path_arg(&root.join("mobile/ios/BridgePreview/GatewayURL.swift")),
            path_arg(&main_path),
            "-o".into(),
            path_arg(&binary),
        ],
        None,
        None,
        None,
    )?;
    run_command(&path_arg(&binary), &[], None, None, None)
}

pub fn generate_native_navigation(root: &Path) -> Result<String> {
    let source = read_text(&root.join("mobile/ios/BridgePreview/App.swift"))?;
    let declaration = source
        .lines()
        .find(|line| line.starts_with("    private var nativeMainNavigation: "))
        .context("missing nativeMainNavigation declaration in App.swift")?;
    let guard = slice_between(
        &source,
        "        if action.targetFrame?.isMainFrame == true, nativeMainNavigation?.web === webView {",
        "        if isIsolatedShell(url)",
    )?;
    let typed = declaration.contains("navigationType: WKNavigationType");
    let token = if typed {
        "(web, generation, url.absoluteString, type)"
    } else {
        "(web, generation, url.absoluteString)"
    };
    let tail = NATIVE_NAVIGATION_1
        .replace("TOKEN", token)
        .replace("GUARD", guard);
    Ok(format!(
        "{NATIVE_NAVIGATION_0}{}{tail}",
        replace_first(declaration, "private ", "")
    ))
}

pub fn run_notification_routing(root: &Path, args: &[String]) -> Result<()> {
    no_extra_args("notification-routing", args)?;
    let work = work_dir(root, ".tmp/ios-notification-routing-tests", false)?;
    let fixture = generate_notification_routing(root)?;
    let main_path = work.join("main.swift");
    let binary = work.join("notification-routing");
    write_text(&main_path, &fixture)?;
    run_command(
        "xcrun",
        &[
            "swiftc".into(),
            "-module-cache-path".into(),
            path_arg(&work.join("cache")),
            path_arg(&main_path),
            "-o".into(),
            path_arg(&binary),
        ],
        None,
        None,
        None,
    )?;
    run_command(&path_arg(&binary), &[], None, None, None)
}

pub fn generate_notification_routing(root: &Path) -> Result<String> {
    let source = read_text(&root.join("mobile/ios/BridgePreview/App.swift"))?;
    let methods = slice_between(
        &source,
        "    func userNotificationCenter(_ center: UNUserNotificationCenter, didReceive response:",
        "    func userNotificationCenter(_ center: UNUserNotificationCenter, willPresent notification:",
    )?;
    let update = slice_between(
        &source,
        "    private var pendingAppUpdateTap",
        "    private func showAppUpdate(_ release:",
    )?;
    let fixture = NOTIFICATION_ROUTING_0.replace("UPDATE_METHODS", update);
    Ok(format!("{fixture}{methods}{NOTIFICATION_ROUTING_1}"))
}

pub fn run_notification_source(root: &Path, args: &[String]) -> Result<()> {
    no_extra_args("notification-source", args)?;
    let work = work_dir(root, ".tmp/ios-notification-source-tests", false)?;
    let (source_swift, main_swift, binary) = prepare_notification_source_bundle(root, &work)?;
    run_command(
        "xcrun",
        &[
            "swiftc".into(),
            "-module-cache-path".into(),
            path_arg(&work.join("cache")),
            path_arg(&source_swift),
            path_arg(&main_swift),
            "-o".into(),
            path_arg(&binary),
        ],
        None,
        None,
        None,
    )?;
    run_command(&path_arg(&binary), &[], None, None, None)
}

pub fn prepare_notification_source_bundle(
    root: &Path,
    work: &Path,
) -> Result<(PathBuf, PathBuf, PathBuf)> {
    let app = work.join("SourceTests.app/Contents");
    fs::create_dir_all(app.join("MacOS"))?;
    fs::create_dir_all(app.join("Resources"))?;
    let plist = plist_xml(&[
        ("CFBundleExecutable", PlistValue::Str("source-tests")),
        (
            "CFBundleIdentifier",
            PlistValue::Str("io.github.try2love.codexbridge.notification-source-tests"),
        ),
        ("CFBundlePackageType", PlistValue::Str("APPL")),
    ]);
    write_text(&app.join("Info.plist"), &plist)?;
    for provider in ["codex", "claude", "deepseek", "zcode", "antigravity"] {
        let icon = root.join(format!("web/client-icons/{provider}.png"));
        let target = app.join(format!("Resources/{provider}.png"));
        fs::copy(&icon, &target)
            .with_context(|| format!("copy {} to {}", icon.display(), target.display()))?;
    }
    let source = read_text(&root.join("mobile/ios/BridgePreview/NotificationSource.swift"))?
        .replace("import UserNotifications", "");
    let source_swift = work.join("source.swift");
    let main_swift = work.join("main.swift");
    write_text(&source_swift, &format!("{NOTIFICATION_SOURCE_0}{source}"))?;
    write_text(&main_swift, NOTIFICATION_SOURCE_1)?;
    Ok((source_swift, main_swift, app.join("MacOS/source-tests")))
}

pub fn run_notification_sources(root: &Path, args: &[String]) -> Result<()> {
    no_extra_args("notification-sources", args)?;
    let work = work_dir(root, ".tmp/ios-notification-source-tests", true)?;
    let swift = generate_notification_sources(root)?;
    let source_path = work.join("main.swift");
    let binary = work.join("sources");
    write_text(&source_path, &swift)?;
    run_command(
        "swiftc",
        &[
            "-module-cache-path".into(),
            path_arg(&work.join("module-cache")),
            path_arg(&root.join("mobile/tests/DirectGatewayFixture.swift")),
            path_arg(&source_path),
            "-o".into(),
            path_arg(&binary),
        ],
        None,
        None,
        None,
    )?;
    run_command(&path_arg(&binary), &[], None, None, None)
}

pub fn generate_notification_sources(root: &Path) -> Result<String> {
    let source = read_text(&root.join("mobile/ios/BridgePreview/App.swift"))?;
    let mut methods = String::new();
    methods.push_str(slice_between_first(
        &source,
        "    private func cancelSync()",
        "    private func sync()",
    )?);
    methods.push_str(slice_between_first(
        &source,
        "    private var inboxDirty:",
        "    private func sourceSwitch(",
    )?);
    methods = methods.replace("private func", "func");
    methods.push_str(slice_between_first(
        &source,
        "    private func channelRecord(",
        "    private var lastChannelProbe",
    )?);
    methods.push_str(slice_between_first(
        &source,
        "    private func preferenceKey(",
        "    private func addresses(",
    )?);
    Ok(NOTIFICATION_SOURCES_0
        .replace("METHODS", &methods)
        .replace("CHANNEL_SELECTION", &channel_selection(root)?))
}

pub fn run_reachability(root: &Path, args: &[String]) -> Result<()> {
    no_extra_args("reachability", args)?;
    let work = work_dir(root, ".tmp/reachability-tests", false)?;
    let main = generate_reachability(root)?;
    let main_path = work.join("main.swift");
    let binary = work.join("probe-tests");
    write_text(&main_path, &main)?;
    let (mut server, state) = start_reachability_server()?;
    let result = (|| {
        run_command(
            "xcrun",
            &[
                "swiftc".into(),
                "-module-cache-path".into(),
                path_arg(&work.join("cache")),
                path_arg(&root.join("mobile/tests/DirectGatewayFixture.swift")),
                path_arg(&main_path),
                "-o".into(),
                path_arg(&binary),
            ],
            Some(root),
            None,
            None,
        )?;
        run_command(&path_arg(&binary), &[server.base_url()], None, None, None)?;
        state.verify()
    })();
    server.shutdown();
    result
}

pub fn generate_reachability(root: &Path) -> Result<String> {
    let source = read_text(&root.join("mobile/ios/BridgePreview/App.swift"))?;
    let (_, after_probe) = source
        .split_once("final class GatewayReachability:")
        .context("missing GatewayReachability in App.swift")?;
    let (probe, _) = after_probe
        .split_once("private final class OfflineReaderResources:")
        .context("missing OfflineReaderResources after GatewayReachability")?;
    Ok(format!(
        "import Foundation\nfinal class GatewayReachability:{probe}{REACHABILITY_0}"
    ))
}
