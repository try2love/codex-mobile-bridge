#[allow(dead_code)]
#[path = "common.rs"]
mod common;
use anyhow::{Context, Result, bail, ensure};
use common::{find_jdk, first, root, run, sdk_bin};
use std::{
    env, fs,
    path::{Path, PathBuf},
    process::{Command, Stdio},
    thread,
    time::{Duration, Instant},
};
const PREFIX: &str = "io.github.try2love.codexbridge";
const PREVIEW: &str = "io.github.try2love.codexbridge.preview";
const CACHE: &str = "io.github.try2love.codexbridge.cachefixture";
const POST: &str = "android.permission.POST_NOTIFICATIONS";
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
enum Kind {
    Menu,
    Cache,
    Home,
    Updates,
}
use Kind::*;
impl Kind {
    fn class(self) -> &'static str {
        match self {
            Menu => "AndroidGatewayMenuTests",
            Cache => "AndroidCloudCacheTests",
            Home => "AndroidCloudHomeTests",
            Updates => "AppUpdateNotificationTests",
        }
    }
    fn full(self) -> bool {
        matches!(self, Home | Updates)
    }
}
struct Options {
    kind: Kind,
    package: String,
    serial: Option<String>,
    adb: Option<PathBuf>,
    apk: Option<PathBuf>,
    key: PathBuf,
    pass: String,
    work: PathBuf,
    cases: Vec<String>,
    scope: Option<&'static str>,
}
impl Options {
    fn parse(kind: Kind, args: impl IntoIterator<Item = String>) -> Result<Self> {
        let mut args = args.into_iter();
        let mut serial = None;
        let mut adb = None;
        let mut apk = None;
        let mut key = None;
        let mut pass = "CMB_ANDROID_STORE_PASSWORD".to_string();
        let mut cases = vec![];
        let (suffix, folder) = match kind {
            Menu => ("preview", "android-gateway-menu-tests"),
            Cache => ("cachefixture", "android-cloud-cache-device-tests"),
            Home => ("cloudhometests", "android-cloud-home-tests"),
            Updates => (
                "updatenotificationtest",
                "android-update-notification-tests",
            ),
        };
        let mut package = format!("{PREFIX}.{suffix}");
        let mut work = root().join(".tmp").join(folder);
        let (mut downloads, mut removal, mut home) = (false, false, false);
        while let Some(arg) = args.next() {
            let (opt, v) = arg
                .split_once('=')
                .map_or((arg.as_str(), None), |(k, v)| (k, Some(v.to_owned())));
            let mut value = || {
                v.clone()
                    .or_else(|| args.next())
                    .filter(|s| !s.is_empty() && !s.starts_with('-'))
                    .with_context(|| format!("missing {opt} value"))
            };
            match opt {
                "--serial" if kind != Updates => serial = Some(value()?),
                "--device" if kind == Updates => serial = Some(value()?),
                "--adb" if !kind.full() => adb = Some(PathBuf::from(value()?)),
                "--apk" if !kind.full() => apk = Some(PathBuf::from(value()?)),
                "--keystore" => key = Some(PathBuf::from(value()?)),
                "--store-pass-env" => pass = value()?,
                "--application-id" if !kind.full() => package = value()?,
                "--work-dir" if kind.full() => work = PathBuf::from(value()?),
                "--case" if kind == Home => {
                    let case = value()?;
                    ensure!(
                        matches!(case.as_str(), "paired-light" | "paired-dark-narrow"),
                        "invalid case"
                    );
                    cases.push(case)
                }
                "--downloads" if kind == Home && v.is_none() => downloads = true,
                "--home-only" if kind == Home && v.is_none() => home = true,
                "--removal-only" if kind == Home && v.is_none() => removal = true,
                _ => bail!("unexpected option {opt}"),
            }
        }
        if kind != Updates {
            let digits = serial
                .as_deref()
                .and_then(|s| s.strip_prefix("emulator-"))
                .context("select a disposable emulator explicitly with --serial emulator-NNNN")?;
            ensure!(
                !digits.is_empty() && digits.bytes().all(|c| c.is_ascii_digit()),
                "invalid emulator serial"
            );
        }
        if kind == Cache {
            ensure!(package == CACHE, "only isolated cachefixture permitted");
        }
        if !kind.full() {
            ensure!(apk.is_some() && adb.is_some(), "--apk and --adb required");
            ensure!(
                package
                    .split('.')
                    .all(|p| p.starts_with(|c: char| c.is_ascii_alphabetic())
                        && p.bytes().all(|c| c.is_ascii_alphanumeric() || c == b'_'))
                    && package.contains('.'),
                "invalid application id"
            );
        }
        ensure!(
            pass.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'_'),
            "invalid password environment name"
        );
        if cases.is_empty() {
            cases = vec!["paired-light".into(), "paired-dark-narrow".into()]
        }
        let scope = if downloads {
            package = format!("{PREFIX}.clouddownloadtests");
            Some("downloads")
        } else if removal {
            package = format!("{PREFIX}.cloudremovaltests");
            Some("removal")
        } else if home {
            Some("home")
        } else {
            None
        };
        Ok(Self {
            kind,
            package,
            serial,
            adb,
            apk,
            key: key.context("--keystore required")?,
            pass,
            work,
            cases,
            scope,
        })
    }
    fn manifest(&self) -> Result<String> {
        let pkg = &self.package;
        let class = self.kind.class();
        if self.kind.full() {
            let src = fs::read_to_string(root().join("mobile/android/AndroidManifest.xml"))?;
            let label = "android:label=\"Codex Bridge\"";
            ensure!(
                src.contains(&format!("package=\"{PREVIEW}\""))
                    && src.contains(label)
                    && src.contains("</manifest>"),
                "unexpected production manifest"
            );
            let replacement = if self.kind == Home {
                "android:label=\"Cloud home tests\" android:debuggable=\"true\""
            } else {
                "android:label=\"Update reminder checks\""
            };
            return Ok(src.replace(PREVIEW,pkg).replacen(label,replacement,1).replace("</manifest>",&format!(r#"<instrumentation android:name="{PREFIX}.{class}" android:targetPackage="{pkg}"/></manifest>"#)));
        }
        let (id, label) = if self.kind == Cache {
            ("cachetest", "Cloud cache regression")
        } else {
            ("menutest", "Menu regression")
        };
        Ok(format!(
            r#"<manifest xmlns:android="http://schemas.android.com/apk/res/android" package="{PREFIX}.{id}"><uses-sdk android:minSdkVersion="26" android:targetSdkVersion="35"/><application android:label="{label}"/><instrumentation android:name="{PREFIX}.{id}.{class}" android:targetPackage="{pkg}"/></manifest>"#
        ))
    }
}
fn collect(base: &Path, ext: &str, recurse: bool) -> Result<Vec<PathBuf>> {
    let mut out = vec![];
    for entry in fs::read_dir(base)? {
        let entry = entry?;
        let p = entry.path();
        let ty = entry.file_type()?;
        if ty.is_dir() && recurse {
            out.extend(collect(&p, ext, true)?)
        } else if ty.is_file() && (ext.is_empty() || p.extension().is_some_and(|e| e == ext)) {
            out.push(p)
        }
    }
    out.sort();
    Ok(out)
}
fn assets(stage: &Path, home: bool) -> Result<()> {
    let root = root();
    fs::create_dir_all(stage)?;
    if home {
        fs::write(stage.join("cmb-cloud.enabled"), "fixture")?;
        fs::copy(
            root.join("mobile/shared/cloud/src/host.js"),
            stage.join("cmb-cloud-host.js"),
        )?;
        fs::copy(
            root.join("mobile/tests/android-cloud-download.html"),
            stage.join("cloud-download.html"),
        )?;
    }
    for dir in [
        "mobile/shared/web",
        "mobile/android/assets",
        "web/client-icons",
    ] {
        let base = root.join(dir);
        if !base.is_dir() {
            continue;
        }
        let icons = dir == "web/client-icons";
        for p in collect(&base, "", false)? {
            let ext = p.extension().and_then(|e| e.to_str());
            if (ext == Some("js") && (!icons || !home)) || (icons && ext == Some("png")) {
                fs::copy(&p, stage.join(p.file_name().unwrap()))?;
            }
        }
    }
    Ok(())
}
fn build(o: &Options, tools_override: Option<&Path>, work: &Path) -> Result<PathBuf> {
    let root = root();
    let tools = match tools_override {
        Some(p) => p.to_owned(),
        None if o.kind == Menu
            || (o.kind == Home && !root.join(".local/tools/mobile").is_dir()) =>
        {
            root.join(".tmp/mobile-tools")
        }
        None => root.join(".local/tools/mobile"),
    };
    let jdk = find_jdk(&tools.join("jdk"))?;
    let bin = jdk.join("bin");
    let sdk = tools.join("sdk");
    let bt = ["aapt2", "aapt2.exe", "aapt2.bat", "aapt2.cmd"]
        .into_iter()
        .find_map(|n| first(&sdk.join("build-tools"), n).ok())
        .context("missing aapt2 below sdk/build-tools")?
        .parent()
        .unwrap()
        .to_owned();
    let android = if o.kind == Updates {
        sdk.join("platforms/android-35/android.jar")
    } else {
        first(&sdk.join("platforms"), "android.jar")?
    };
    ensure!(
        o.key.is_file() && env::var_os(&o.pass).is_some_and(|p| !p.is_empty()),
        "existing fixture keystore and password environment required"
    );
    let path = env::join_paths(
        std::iter::once(bin.clone())
            .chain(env::split_paths(&env::var_os("PATH").unwrap_or_default())),
    )?;
    let tool = |p: PathBuf| {
        let mut c = Command::new(p);
        c.current_dir(&root)
            .env("JAVA_HOME", &jdk)
            .env("PATH", &path);
        c
    };
    let src = root.join("mobile/android");
    let tests = root.join("mobile/tests");
    let zxing = tools.join("zxing-core-3.5.3.jar");
    let manifest = work.join("AndroidManifest.xml");
    fs::write(&manifest, o.manifest()?)?;
    let classes = work.join("classes");
    let generated = work.join("gen");
    let dex = work.join("dex");
    let stage = work.join("stage");
    for dir in [&classes, &generated, &dex, &stage] {
        fs::create_dir(dir)?;
    }
    let base = work.join("base.apk");
    let mut link = tool(sdk_bin(&bt, "aapt2"));
    link.args(["link", "-I"])
        .arg(&android)
        .arg("--manifest")
        .arg(manifest)
        .arg("-o")
        .arg(&base);
    let mut cp = vec![&android];
    let mut java = vec![tests.join(format!("{}.java", o.kind.class()))];
    if o.kind.full() {
        let resources = work.join("resources.zip");
        run(tool(sdk_bin(&bt, "aapt2"))
            .args(["compile", "--dir"])
            .arg(src.join("res"))
            .arg("-o")
            .arg(&resources))?;
        link.arg("--java").arg(&generated).arg(resources);
        cp.push(&zxing);
    }
    run(&mut link)?;
    if o.kind.full() {
        java.extend(
            collect(&src.join("src"), "java", true)?
                .into_iter()
                .filter(|p| o.kind != Home || !p.ends_with("CloudNative.java")),
        );
        java.extend(collect(&generated, "java", true)?);
        if o.kind == Home {
            java.extend([
                tests.join("AndroidCloudDownloadFixture.java"),
                tests.join("DisplayStorageTests.java"),
            ]);
        }
    }
    run(tool(sdk_bin(&bin, "javac"))
        .args(["--release", "8", "-encoding", "UTF-8", "-classpath"])
        .arg(env::join_paths(cp)?)
        .arg("-d")
        .arg(&classes)
        .args(java))?;
    let mut d8 = tool(sdk_bin(&bt, "d8"));
    d8.arg("--lib")
        .arg(&android)
        .args(["--min-api", "26", "--output"])
        .arg(&dex)
        .args(collect(&classes, "class", true)?);
    if o.kind.full() {
        d8.arg(zxing);
    }
    run(&mut d8)?;
    for file in collect(&dex, "dex", false)? {
        fs::copy(&file, stage.join(file.file_name().unwrap()))?;
    }
    ensure!(stage.join("classes.dex").is_file(), "no classes.dex");
    if o.kind.full() {
        let dir = stage.join("assets");
        assets(&dir, o.kind == Home)?;
        let shell = dir.join("offline-shell");
        let builder = env::current_exe()?
            .with_file_name(format!("build-offline-shell{}", env::consts::EXE_SUFFIX));
        if builder.is_file() {
            run(tool(builder).arg(&shell))?;
        } else {
            anyhow::bail!(
                "build-offline-shell binary unavailable alongside test runner; compile bridge-tools offline-shell builder first"
            );
        }
        ensure!(
            !collect(&shell, "", true)?.is_empty(),
            "empty offline shell"
        );
    }
    // Use the JDK ZIP updater without creating a JAR manifest. Align after adding dex and assets.
    run(tool(sdk_bin(&bin, "jar"))
        .arg("uMf")
        .arg(&base)
        .arg("-C")
        .arg(stage)
        .arg("."))?;
    let aligned = work.join("aligned.apk");
    run(tool(sdk_bin(&bt, "zipalign"))
        .args(["-f", "4"])
        .arg(base)
        .arg(&aligned))?;
    let out = o.work.join(if o.kind == Home {
        "fixture.apk"
    } else {
        "test.apk"
    });
    run(tool(sdk_bin(&bt, "apksigner"))
        .args(["sign", "--ks"])
        .arg(o.key.canonicalize()?)
        .arg("--ks-pass")
        .arg(format!("env:{}", o.pass))
        .arg("--out")
        .arg(&out)
        .arg(aligned))?;
    if o.kind == Home {
        run(tool(sdk_bin(&bt, "apksigner")).arg("verify").arg(&out))?;
    }
    if let Some(apk) = &o.apk {
        let badge = tool(sdk_bin(&bt, "aapt2"))
            .args(["dump", "badging"])
            .arg(apk.canonicalize()?)
            .output()?;
        ensure!(
            badge.status.success() && matches_package(&badge.stdout, &o.package),
            "refusing APK outside requested fixture package"
        );
    }
    Ok(o.adb
        .clone()
        .unwrap_or_else(|| sdk_bin(&sdk.join("platform-tools"), "adb")))
}
fn matches_package(badge: &[u8], pkg: &str) -> bool {
    badge.starts_with(format!("package: name='{pkg}'").as_bytes())
}
fn path_str(p: &Path) -> Result<&str> {
    p.to_str().context("invalid path")
}
// Capture binary evidence separately from stderr. File-backed output prevents pipe deadlocks.
fn adb(adb: &Path, serial: &str, tmp: &Path, args: &[&str]) -> Result<(Vec<u8>, Vec<u8>)> {
    let mut c = Command::new(adb);
    c.current_dir(root());
    c.args(["-s", serial]).args(args);
    let stdout = tmp.join("stdout");
    let stderr = tmp.join("stderr");
    let mut child = c
        .stdout(Stdio::from(fs::File::create(&stdout)?))
        .stderr(Stdio::from(fs::File::create(&stderr)?))
        .spawn()
        .context("adb unavailable")?;
    let start = Instant::now();
    let status = loop {
        if let Some(status) = child.try_wait()? {
            break status;
        }
        if args.starts_with(&["shell", "am", "instrument", "-w"])
            && args.len() == 5
            && start.elapsed() >= Duration::from_secs(120)
        {
            let _ = child.kill();
            let _ = child.wait();
            bail!("adb timed out after 120s")
        }
        thread::sleep(Duration::from_millis(40));
    };
    let err = fs::read(stderr)?;
    ensure!(
        status.success(),
        "adb failed: {status}: {}",
        String::from_utf8_lossy(&err)
    );
    Ok((fs::read(stdout)?, err))
}
type Device<'a> = dyn FnMut(&[&str]) -> Result<(Vec<u8>, Vec<u8>)> + 'a;
fn text(d: &mut Device, args: &[&str]) -> Result<String> {
    Ok(String::from_utf8(d(args)?.0)?)
}
fn execute(o: &Options, d: &mut Device) -> Result<()> {
    let pkg = o.package.as_str();
    let work = &o.work;
    let class = o.kind.class();
    if o.kind == Home {
        return cloud_home(o, d);
    }
    let test = work.join("test.apk");
    if o.kind == Updates {
        let installed = text(d, &["shell", "pm", "list", "packages", pkg])?;
        ensure!(
            !installed
                .lines()
                .any(|s| s.trim() == format!("package:{pkg}")),
            "fixture already installed; inspect ownership first"
        );
        d(&["install", path_str(&test)?])?;
        d(&["shell", "pm", "grant", pkg, POST])?;
        for phase in ["normal", "restart", "denied", "channel"] {
            match phase {
                "denied" => {
                    d(&["shell", "pm", "revoke", pkg, POST])?;
                }
                "channel" => {
                    d(&["shell", "pm", "grant", pkg, POST])?;
                }
                _ => {}
            }
            let output = text(
                d,
                &[
                    "shell",
                    "am",
                    "instrument",
                    "-w",
                    "-e",
                    "phase",
                    phase,
                    &format!("{pkg}/{PREFIX}.{class}"),
                ],
            )?;
            fs::write(work.join(format!("{phase}.log")), &output)?;
            println!("{output}");
            ensure!(
                output.contains(&format!("result=PASS {phase}")) && !output.contains("failure="),
                "acceptance failed; fixture retained for diagnosis"
            );
        }
        d(&[
            "pull",
            &format!("/sdcard/Android/data/{pkg}/files/update-tests"),
            path_str(&work.join("evidence"))?,
        ])?;
        d(&["uninstall", pkg])?;
    } else {
        d(&[
            "install",
            "-r",
            path_str(o.apk.as_ref().context("missing APK")?)?,
        ])?;
        d(&["install", "-r", path_str(&test)?])?;
        d(&["shell", "pm", "grant", pkg, POST])?;
        let id = if o.kind == Cache {
            "cachetest"
        } else {
            "menutest"
        };
        let (stdout, stderr) = d(&[
            "shell",
            "am",
            "instrument",
            "-w",
            &format!("{PREFIX}.{id}/.{class}"),
        ])?;
        fs::write(
            work.join("result.txt"),
            [stdout.as_slice(), stderr.as_slice()].concat(),
        )?;
        let s = String::from_utf8(stdout)?;
        println!("{s}");
        if o.kind == Menu {
            d(&[
                "pull",
                &format!("/sdcard/Android/data/{pkg}/files/gateway-menu-tests"),
                path_str(work)?,
            ])?;
        }
        ensure!(
            s.contains("result=PASS ") && !s.contains("failure="),
            "instrumentation failed; see result.txt"
        );
    }
    Ok(())
}
fn cloud_home(o: &Options, d: &mut Device) -> Result<()> {
    let pkg = o.package.as_str();
    let work = &o.work;
    d(&["install", "-r", path_str(&work.join("fixture.apk"))?])?;
    let size = text(d, &["shell", "wm", "size"])?;
    let size = size
        .lines()
        .find_map(|l| l.strip_prefix("Override size: "))
        .unwrap_or("reset")
        .trim();
    let font = text(d, &["shell", "settings", "get", "system", "font_scale"])?;
    let font = font.trim();
    let night = text(d, &["shell", "cmd", "uimode", "night"])?;
    let night = night.trim().rsplit(": ").next().unwrap();
    ensure!(
        (size == "reset" || size.bytes().all(|c| c == b'x' || c.is_ascii_digit()))
            && font.parse::<f64>().is_ok()
            && night.bytes().all(|c| c.is_ascii_alphabetic()),
        "invalid original display settings"
    );
    let result = (|| -> Result<()> {
        for case in &o.cases {
            let narrow = case.ends_with("narrow");
            let (s, f, n, theme, lang) = if narrow {
                ("840x1800", "1.3", "yes", "dark", "en")
            } else {
                ("reset", "1.0", "no", "light", "zh")
            };
            d(&["shell", "wm", "size", s])?;
            d(&["shell", "settings", "put", "system", "font_scale", f])?;
            d(&["shell", "cmd", "uimode", "night", n])?;
            let mut args = vec![
                "shell",
                "am",
                "instrument",
                "-w",
                "-r",
                "-e",
                "theme",
                theme,
                "-e",
                "language",
                lang,
                "-e",
                "name",
                case.as_str(),
            ];
            if let Some(scope) = o.scope {
                args.extend(["-e", "scope", scope])
            }
            let component = format!("{pkg}/{PREFIX}.AndroidCloudHomeTests");
            args.push(&component);
            let output = text(d, &args)?;
            fs::write(work.join(format!("{case}.log")), &output)?;
            println!("{output}");
            let target = work.join(case);
            fs::create_dir_all(&target)?;
            ensure!(
                target.canonicalize()?.starts_with(work.canonicalize()?),
                "unsafe evidence directory"
            );
            let folder = format!("files/cloud-home-{case}");
            let mut passed = false;
            for file in text(d, &["shell", "run-as", pkg, "ls", &folder])?.lines() {
                ensure!(
                    !file.is_empty()
                        && !matches!(file, "." | "..")
                        && file
                            .bytes()
                            .all(|c| c.is_ascii_alphanumeric() || b"._-".contains(&c)),
                    "invalid evidence filename"
                );
                let bytes = d(&[
                    "exec-out",
                    "run-as",
                    pkg,
                    "cat",
                    &format!("{folder}/{file}"),
                ])?
                .0;
                let dest = target.join(file);
                ensure!(!dest.is_symlink(), "invalid evidence link");
                fs::write(dest, &bytes)?;
                if file == "result.json" {
                    passed =
                        serde_json::from_slice::<serde_json::Value>(&bytes)?["status"] == "passed";
                }
            }
            ensure!(
                output
                    .lines()
                    .any(|l| l.trim() == "INSTRUMENTATION_CODE: 0")
                    && !output.contains("failure=")
                    && passed,
                "cloud home regression failed: {case}"
            );
        }
        Ok(())
    })();
    // Attempt every restoration even after an instrumentation or evidence error.
    let restored = [
        d(&["shell", "wm", "size", size]),
        d(&["shell", "settings", "put", "system", "font_scale", font]),
        d(&["shell", "cmd", "uimode", "night", night]),
        d(&["shell", "am", "force-stop", pkg]),
    ];
    for r in restored {
        r.context("failed to restore device state")?;
    }
    result?;
    println!("PASS production Android cloud home regression. Device settings restored.");
    Ok(())
}
pub fn main_for(name: &str) -> Result<()> {
    let kind = match name {
        "test-android-app-updates" => Updates,
        "test-android-cloud-home" => Home,
        "test-android-cloud-cache-device" => Cache,
        "test-android-gateway-menu" => Menu,
        _ => bail!("unexpected test"),
    };
    if env::args()
        .skip(1)
        .any(|a| matches!(a.as_str(), "--help" | "-h"))
    {
        println!(
            "{name} --keystore PATH [--store-pass-env NAME] {}",
            match kind {
                Updates => "[--device SERIAL] [--work-dir PATH] (build only without device)",
                Home =>
                    "--serial emulator-NNNN [--case paired-light|paired-dark-narrow] [--home-only] [--removal-only] [--downloads] [--work-dir PATH]",
                _ =>
                    "--serial emulator-NNNN --adb PATH --apk PATH [--application-id ID] (disposable emulator only; resets fixture preferences)",
            }
        );
        return Ok(());
    }
    let mut o = Options::parse(kind, env::args().skip(1))?;
    o.work = std::path::absolute(&o.work)?;
    if let Some(apk) = &mut o.apk {
        *apk = std::path::absolute(&*apk)?;
    }
    let tmp = root().join(".tmp");
    fs::create_dir_all(&tmp)?;
    if kind == Updates {
        let absolute = &o.work;
        ensure!(
            !absolute
                .components()
                .any(|p| matches!(p, std::path::Component::ParentDir))
                && absolute.starts_with(&tmp),
            "update work-dir must be inside .tmp"
        );
        for p in absolute.ancestors().take_while(|p| *p != tmp) {
            ensure!(!p.is_symlink(), "unsafe work-dir");
        }
    }
    fs::create_dir_all(&o.work)?;
    if kind == Updates {
        ensure!(
            o.work.canonicalize()?.starts_with(tmp.canonicalize()?),
            "work-dir outside .tmp"
        );
    }
    let temp = tempfile::Builder::new().prefix(name).tempdir_in(&o.work)?;
    let path = build(&o, None, temp.path())?;
    if let Some(serial) = &o.serial {
        let adb_path = path.canonicalize()?;
        execute(&o, &mut |args| adb(&adb_path, serial, temp.path(), args))?;
    }
    Ok(())
}
#[cfg(test)]
#[path = "device_tests.rs"]
mod tests;
