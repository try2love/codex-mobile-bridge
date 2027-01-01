use super::*;
fn opts(k: Kind, extra: &str) -> Result<Options> {
    let base = match k {
        Updates => "",
        Home => "--serial emulator-5556",
        _ => "--serial emulator-5556 --adb test-adb --apk test.apk",
    };
    Options::parse(
        k,
        format!("--keystore fake {base} {extra}")
            .split_whitespace()
            .map(str::to_owned),
    )
}
fn work() -> tempfile::TempDir {
    let p = root().join(".tmp");
    fs::create_dir_all(&p).unwrap();
    tempfile::tempdir_in(p).unwrap()
}
#[test]
fn gates() {
    for kind in [Menu, Home, Cache] {
        for serial in ["USB", "emulator-", "emulator-555x"] {
            assert!(opts(kind, &format!("--serial {serial}")).is_err())
        }
    }
    assert!(opts(Cache, &format!("--application-id {PREVIEW}")).is_err());
    assert!(opts(Home, "--case ../out").is_err());
    assert!(opts(Updates, "").unwrap().serial.is_none());
    assert!(!matches_package(
        format!("package: name='{CACHE}2'").as_bytes(),
        CACHE
    ));
    assert!(matches_package(
        format!("package: name='{CACHE}' versionCode='2'").as_bytes(),
        CACHE
    ));
}
#[test]
fn manifests_and_assets() {
    for k in [Menu, Cache, Updates, Home] {
        let opt = opts(k, "").unwrap();
        let m = opt.manifest().unwrap();
        assert!(m.contains(k.class()) && m.contains(&format!("targetPackage=\"{}\"", opt.package)));
        if k.full() {
            assert!(!m.contains(PREVIEW));
            let dir = work();
            assets(dir.path(), k == Home).unwrap();
            assert_eq!(dir.path().join("cloud-download.html").is_file(), k == Home);
            assert!(!collect(dir.path(), "png", false).unwrap().is_empty());
        }
    }
}
#[test]
fn updates() {
    let tmp = work();
    let mut o = opts(Updates, "--device fake").unwrap();
    o.work = tmp.path().into();
    for mode in ["installed", "restart", "ok"] {
        let mut calls = vec![];
        let r = execute(&o, &mut |a| {
            calls.push(a.join(" "));
            let out = if mode == "installed" {
                format!("package:{}\n", o.package)
            } else if a.contains(&"instrument") && a[6] != mode {
                format!("result=PASS {}", a[6])
            } else {
                String::new()
            };
            Ok((out.into_bytes(), vec![]))
        });
        assert_eq!(r.is_ok(), mode == "ok");
        assert_eq!(calls.last().unwrap().starts_with("uninstall"), mode == "ok");
        if mode == "installed" {
            assert_eq!(calls.len(), 1)
        }
        if mode == "ok" {
            assert!(
                calls[5].contains("revoke")
                    && calls[7].contains("grant")
                    && calls[9].starts_with("pull")
            );
        }
    }
}
#[test]
fn menu_and_cache_results() {
    for k in [Menu, Cache] {
        let tmp = work();
        let mut o = opts(k, "").unwrap();
        o.work = tmp.path().into();
        for s in [
            "result=PASS complete",
            "result=PASS complete failure=oops",
            "no",
        ] {
            let mut calls = vec![];
            let r = execute(&o, &mut |a| {
                calls.push(a.join(" "));
                Ok((s.as_bytes().to_vec(), b"stderr".to_vec()))
            });
            assert_eq!(r.is_ok(), s.ends_with("complete"));
            assert_eq!(calls.len(), if k == Menu { 5 } else { 4 });
            assert_eq!(
                fs::read_to_string(o.work.join("result.txt")).unwrap(),
                format!("{s}stderr")
            );
        }
    }
}
#[test]
fn home_evidence_and_cleanup() {
    let tmp = work();
    for scope in ["--downloads", "--removal-only", "--home-only", ""] {
        let mut o = opts(Home, scope).unwrap();
        o.work = tmp.path().into();
        for mode in ["pass", "stale", "bad-name", "failure", "interrupted"] {
            let mut calls = vec![];
            let r = execute(&o, &mut |a| {
                calls.push(a.join(" "));
                let out = match a {
                    ["shell", "wm", "size"] => "Override size: 900x1900",
                    ["shell", "settings", "get", ..] => "1.1",
                    ["shell", "cmd", "uimode", "night"] => "Night mode: auto",
                    ["shell", "am", "instrument", ..] => match mode {
                        "interrupted" => bail!("timeout"),
                        "failure" => "failure=error\nINSTRUMENTATION_CODE: 0",
                        _ => "INSTRUMENTATION_CODE: 0",
                    },
                    ["shell", "run-as", ..] => match mode {
                        "stale" => "",
                        "bad-name" => "../escape",
                        _ => "result.json",
                    },
                    ["exec-out", ..] => r#"{"status":"passed"}"#,
                    _ => "",
                };
                Ok((out.as_bytes().to_vec(), vec![]))
            });
            assert_eq!(r.is_ok(), mode == "pass");
            let end = &calls[calls.len() - 4..];
            assert!(
                end[0].ends_with("900x1900")
                    && end[1].ends_with("1.1")
                    && end[2].ends_with("auto")
                    && end[3].contains("force-stop")
            );
            if mode == "pass" {
                assert!(
                    calls
                        .iter()
                        .any(|c| c.contains("theme dark -e language en"))
                );
                if let Some(s) = o.scope {
                    assert!(calls.iter().any(|c| c.contains(&format!("scope {s}"))));
                }
            }
        }
    }
}

#[test]
fn build_pipeline_orders_tools_and_validates_package() {
    let dir = work();
    let tools = dir.path().join("tools");
    let jdk = tools.join("jdk/fake/Contents/Home/bin");
    let bt = tools.join("sdk/build-tools/35.0.0");
    let plat = tools.join("sdk/platforms/android-35");
    for d in [&jdk, &bt, &plat, &tools.join("sdk/platform-tools")] {
        fs::create_dir_all(d).unwrap();
    }
    for f in [
        "sdk/platforms/android-35/android.jar",
        "zxing-core-3.5.3.jar",
        "test.keystore",
        "target.apk",
    ] {
        fs::write(tools.join(f), b"stub").unwrap();
    }
    let log = dir.path().join("calls.log");
    let ext = if cfg!(windows) { ".cmd" } else { "" };
    for (base, name) in [
        (&jdk, "javac"),
        (&jdk, "jar"),
        (&bt, "aapt2"),
        (&bt, "d8"),
        (&bt, "zipalign"),
        (&bt, "apksigner"),
    ] {
        let script = base.join(format!("{name}{ext}"));
        let body = if cfg!(windows) {
            format!(
                r#"@echo off
echo {name} %*>>"{}"
if "%1"=="dump" echo package: name='{CACHE}' versionCode='1'
if "{name}"=="javac" echo ok>"%~8/Stub.class"
if "{name}"=="d8" echo ok>"%~6/classes.dex"
if "{name}"=="aapt2" if "%1"=="link" echo zip>"%~7"
if "{name}"=="zipalign" copy /Y "%~3" "%~4" >nul
if "{name}"=="apksigner" if "%1"=="sign" echo signed>"%~7"
"#,
                log.display()
            )
        } else {
            format!(
                r#"#!/bin/sh
echo "{name} $*" >> '{}'
[ "$1" = dump ] && echo "package: name='{CACHE}' versionCode='1'"
[ "{name}" = javac ] && touch "$8/Stub.class"
[ "{name}" = d8 ] && touch "$6/classes.dex"
[ "{name}" = aapt2 ] && [ "$1" = link ] && touch "$7"
[ "{name}" = zipalign ] && cp "$3" "$4"
[ "{name}" = apksigner ] && [ "$1" = sign ] && touch "$7"
exit 0
"#,
                log.display()
            )
        };
        fs::write(&script, body).unwrap();
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            fs::set_permissions(&script, fs::Permissions::from_mode(0o700)).unwrap();
        }
    }
    let mut o = Options::parse(
        Cache,
        [
            "--serial",
            "emulator-5556",
            "--adb",
            "adb",
            "--apk",
            tools.join("target.apk").to_str().unwrap(),
            "--keystore",
            tools.join("test.keystore").to_str().unwrap(),
            "--store-pass-env",
            "PATH",
        ]
        .map(str::to_owned),
    )
    .unwrap();
    o.work = dir.path().join("out");
    fs::create_dir_all(&o.work).unwrap();
    let stage = dir.path().join("stage");
    fs::create_dir_all(&stage).unwrap();
    build(&o, Some(&tools), &stage).unwrap();
    let recorded = fs::read_to_string(&log).unwrap();
    for step in [
        "aapt2 link",
        "javac --release 8",
        "d8 --lib",
        "jar uMf",
        "zipalign -f 4",
        "apksigner sign",
        "aapt2 dump badging",
    ] {
        assert!(recorded.contains(step), "missing {step} in {recorded}");
    }
    assert!(o.work.join("test.apk").is_file());
}
