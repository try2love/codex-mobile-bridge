use super::*;
use crate::{CodexOwnerIdentity, Source, ThreadProvenance};
use serde_json::json;
fn path(value: &str) -> CanonicalPath {
    CanonicalPath::new(value, PathFlavor::Windows).unwrap()
}
fn process(pid: u32, created: u64, image: &str, parent_pid: u32) -> HostedProcessIdentity {
    HostedProcessIdentity {
        process: DaemonProcessIdentity {
            pid,
            creation_token: created.to_string(),
            image: path(image),
            user_identity: "S-1-5-21-fixture".into(),
        },
        parent_pid,
    }
}
fn fixture() -> CodexOwnerIdentity {
    let native = process(30, 300, r"C:\Native\codex.exe", 20);
    CodexOwnerIdentity {
        thread: ThreadProvenance {
            thread_id: Uuid::new_v4(),
            source: Source::Desktop,
            provider: "fixture-provider".into(),
            cwd: path(r"C:\project"),
        },
        proxy_generation: 1,
        runtime: RuntimeOwnerIdentity {
            codex_home: path(r"C:\profile\.codex"),
            selected_executable: native.process.image.clone(),
            selected_version: "0.180.0".into(),
            daemon: native.process,
            socket: RuntimeEndpointIdentity::Hosted {
                hosted: Box::new(HostedRuntimeIdentity {
                    generation: Uuid::new_v4(),
                    record_path: path(r"C:\profile\.codex\bridge-rust-hosted\active.json"),
                    pipe_name: format!(r"\\.\pipe\cmb-codex-hosted-{}", Uuid::new_v4()),
                    home_object_id: "windows:volume:file".into(),
                    app: process(10, 100, r"C:\Apps\Codex.exe", 1),
                    host: None,
                    adapter: process(20, 200, r"C:\Bridge\bridge-codex-hosted.exe", 10),
                    native_parent_pid: 20,
                }),
            },
        },
    }
}
fn proof(owner: &mut CodexOwnerIdentity) -> &mut HostedRuntimeIdentity {
    match &mut owner.runtime.socket {
        RuntimeEndpointIdentity::Hosted { hosted } => hosted,
        _ => unreachable!(),
    }
}
fn posix_fixture() -> CodexOwnerIdentity {
    let posix = |p: &str| CanonicalPath::new(p, PathFlavor::Posix).unwrap();
    let mut owner = fixture();
    owner.thread.cwd = posix("/workspace");
    owner.runtime.codex_home = posix("/home/user/.codex");
    owner.runtime.daemon.image = posix("/opt/codex/codex");
    owner.runtime.selected_executable = owner.runtime.daemon.image.clone();
    owner.runtime.daemon.user_identity = "uid:1000:linux:boot:pid:[1]".into();
    let p = proof(&mut owner);
    p.record_path = posix("/home/user/.codex/bridge-rust-hosted/active.json");
    p.pipe_name = format!(
        "/home/user/.codex/bridge-rust-hosted/control-{}.sock",
        Uuid::new_v4()
    );
    p.home_object_id = "unix:device:inode".into();
    p.app.process.image = posix("/opt/codex/Codex");
    p.adapter.process.image = posix("/home/user/.codex/bridge-rust-hosted/bin/adapter");
    for member in [&mut p.app, &mut p.adapter] {
        member.process.user_identity = "uid:1000:linux:boot:pid:[1]".into();
    }
    owner
}
#[test]
fn posix_hosted_owner_requires_private_endpoint_and_same_platform_chain() {
    let owner = posix_fixture();
    owner.validate().unwrap();
    for endpoint in [
        "/tmp/control.sock".to_owned(),
        format!(
            "/home/other/.codex/bridge-rust-hosted/control-{}.sock",
            Uuid::new_v4()
        ),
        "/home/user/.codex/bridge-rust-hosted/control-00000000-0000-0000-0000-000000000000.sock"
            .to_owned(),
    ] {
        let mut changed = owner.clone();
        proof(&mut changed).pipe_name = endpoint;
        assert!(changed.validate().is_err());
    }
    let mut changed = owner.clone();
    proof(&mut changed).adapter.process.image = path(r"C:\other.exe");
    assert!(changed.validate().is_err());
    let mut changed = owner.clone();
    proof(&mut changed).native_parent_pid = 10;
    assert!(changed.validate().is_err());
}
#[test]
fn macos_utility_receipt_is_limited_to_the_selected_app_frameworks() {
    let posix = |p: &str| CanonicalPath::new(p, PathFlavor::Posix).unwrap();
    let mut owner = posix_fixture();
    let p = proof(&mut owner);
    p.app.process.image = posix("/Applications/Codex.app/Contents/MacOS/Codex");
    let mut helper = p.app.clone();
    helper.process.pid = 15;
    helper.process.creation_token = "150".into();
    helper.parent_pid = p.app.process.pid;
    helper.process.image = posix(
        "/Applications/Codex.app/Contents/Frameworks/Runtime.framework/Helpers/Codex Helper.app/Contents/MacOS/Codex Helper",
    );
    p.host = Some(helper);
    p.adapter.parent_pid = 15;
    owner.validate().unwrap();
    for image in [
        "/Applications/Other.app/Contents/Frameworks/Codex Helper.app/Contents/MacOS/Codex Helper",
        "/Applications/Codex.app/Contents/Resources/Codex Helper.app/Contents/MacOS/Codex Helper",
        "/Applications/Codex.app/Contents/Frameworks-other/Codex Helper.app/Contents/MacOS/Codex Helper",
        "/Applications/Codex.app/Contents/Frameworks/unbundled-helper",
    ] {
        let mut changed = owner.clone();
        proof(&mut changed).host.as_mut().unwrap().process.image = posix(image);
        assert!(changed.validate().is_err());
    }
}
#[test]
fn native_receipt_endpoint_keeps_its_exact_shape_and_rejects_mixed_proofs() {
    let native = RuntimeSocketIdentity {
        path: path(r"C:\profile\app-server-control\app-server-control.sock"),
        peer_pid: 30,
    };
    let json = serde_json::to_value(&native).unwrap();
    let decoded: RuntimeEndpointIdentity = serde_json::from_value(json.clone()).unwrap();
    assert_eq!(decoded.native(), Some(&native));
    assert_eq!(serde_json::to_value(decoded).unwrap(), json);
    let mut mixed = json;
    mixed["hosted"] = serde_json::to_value(fixture().runtime.socket.hosted().unwrap()).unwrap();
    assert!(serde_json::from_value::<RuntimeEndpointIdentity>(mixed).is_err());
    assert!(serde_json::from_value::<RuntimeEndpointIdentity>(json!({"legacyHosted":{}})).is_err());
}
#[test]
fn hosted_desktop_owner_requires_its_exact_process_chain_and_endpoint() {
    let original = fixture();
    assert!(original.validate().is_ok());
    let changes: &[fn(&mut CodexOwnerIdentity)] = &[
        |o| o.thread.source = Source::Cli,
        |o| proof(o).generation = Uuid::nil(),
        |o| proof(o).app.process.pid = 20,
        |o| proof(o).adapter.parent_pid = 30,
        |o| proof(o).native_parent_pid = 10,
        |o| proof(o).adapter.process.user_identity = "other-user".into(),
        |o| proof(o).adapter.process.creation_token = "301".into(),
        |o| proof(o).home_object_id.clear(),
        |o| proof(o).record_path = path(r"C:\other\bridge-rust-hosted\active.json"),
        |o| proof(o).record_path = path(r"C:\profile\.codex\other.json"),
        |o| proof(o).pipe_name = r"\\.\pipe\other-provider".into(),
    ];
    for change in changes {
        let mut changed = original.clone();
        change(&mut changed);
        assert!(changed.validate().is_err(), "{changed:?}");
    }
    let mut changed = original.clone();
    proof(&mut changed).generation = Uuid::new_v4();
    assert!(changed.validate().is_ok());
    assert!(original.ensure_same_owner(&changed).is_err());
    let mut changed = original.clone();
    let utility = process(15, 150, r"C:\Apps\Codex.exe", 10);
    proof(&mut changed).adapter.parent_pid = 15;
    proof(&mut changed).host = Some(utility);
    assert!(changed.validate().is_ok());
    assert!(original.ensure_same_owner(&changed).is_err());
}
