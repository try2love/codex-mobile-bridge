//! Hosted acceptance for the published Windows installer lineage.
use super::*;
use gateway::Gateway;
use profile::Profile;
use serde::Deserialize;
use std::{
    process::{Child, Stdio},
    thread,
    time::{Duration, Instant},
};

mod gateway;
mod owner;
mod profile;

#[derive(Deserialize)]
struct Official {
    application: PathBuf,
    runtime: PathBuf,
    package: String,
}

pub(super) fn wait_child(child: &mut Child, seconds: u64) -> Result<()> {
    let until = Instant::now() + Duration::from_secs(seconds);
    loop {
        if let Some(status) = child.try_wait()? {
            ensure!(
                status.success(),
                "Acceptance subprocess exited with {status}"
            );
            return Ok(());
        }
        ensure!(Instant::now() < until, "Acceptance subprocess timed out");
        thread::sleep(Duration::from_millis(100));
    }
}

fn files_named(root: &Path, accept: impl Fn(&str) -> bool) -> Result<Vec<PathBuf>> {
    let mut found = Vec::new();
    if !root.try_exists()? {
        return Ok(found);
    }
    let mut folders = vec![root.to_owned()];
    while let Some(dir) = folders.pop() {
        ensure!(
            fs::symlink_metadata(&dir)?.is_dir(),
            "Unsafe artifact directory"
        );
        for entry in fs::read_dir(&dir)? {
            let entry = entry?;
            let meta = fs::symlink_metadata(entry.path())?;
            #[cfg(windows)]
            ensure!(
                std::os::windows::fs::MetadataExt::file_attributes(&meta) & 0x400 == 0,
                "Artifact contains a reparse point"
            );
            if meta.is_dir() {
                folders.push(entry.path());
            } else {
                ensure!(meta.is_file(), "Unsupported artifact entry");
                if accept(&entry.file_name().to_string_lossy()) {
                    found.push(entry.path());
                }
            }
        }
    }
    Ok(found)
}

fn unique_file(root: &Path, name: &str) -> Result<PathBuf> {
    let mut files = files_named(root, |s| s.eq_ignore_ascii_case(name))?;
    ensure!(files.len() == 1, "Expected exactly one {name}");
    Ok(files.remove(0))
}

fn read_json(path: &Path) -> Result<Value> {
    let meta = fs::symlink_metadata(path)?;
    ensure!(
        meta.is_file() && meta.len() <= 1_048_576,
        "Invalid profile record"
    );
    Ok(serde_json::from_slice(&fs::read(path)?)?)
}

fn same_file(expected: &Path, value: &Value) -> Result<bool> {
    let path = Path::new(value.as_str().context("Missing absolute path")?);
    Ok(path.is_absolute()
        && path.try_exists()?
        && expected.try_exists()?
        && normalize_path_case(expected)? == normalize_path_case(path)?)
}

fn digest(path: &Path) -> Result<String> {
    let mut hash = Sha256::new();
    std::io::copy(&mut fs::File::open(path)?, &mut hash)?;
    Ok(hex::encode(hash.finalize()))
}

fn assert_retained(files: &[(PathBuf, Vec<u8>)]) -> Result<()> {
    for (path, bytes) in files {
        ensure!(
            fs::read(path)? == *bytes,
            "Installation changed the retained profile"
        );
    }
    Ok(())
}

struct Acceptance<'a> {
    root: &'a Path,
    work: &'a Path,
    distribution: PathBuf,
    official: Option<Official>,
    profile: Option<Profile>,
    may_quit: bool,
    report: Value,
}

impl Acceptance<'_> {
    fn execute(&mut self) -> Result<()> {
        require_hosted_windows()?;
        let runner = SystemRunner;
        let source =
            runner.check_output("git", &["rev-parse".into(), "HEAD".into()], Some(self.root))?;
        let product = env::var("SOURCE_REF")?;
        ensure!(
            product.len() == 40
                && product
                    .bytes()
                    .all(|b| b.is_ascii_hexdigit() && !b.is_ascii_uppercase()),
            "Invalid product commit"
        );
        self.report["source"] = json!(source.trim());
        self.report["productSource"] = json!(product);
        let version = read_json(&self.root.join("package.json"))?;
        let version = version["version"]
            .as_str()
            .context("Product version missing")?;
        let candidate = unique_file(
            &self.root.join(".tmp/windows-official-artifact"),
            &format!("Codex-Mobile-Bridge-{version}-Windows-x64-Setup.exe"),
        )?;
        self.report["gatewayPackageSha256"] = json!(digest(&candidate)?);
        let baseline =
            previous_gateway_with(self.work, self.root, &runner, require_hosted_windows)?;
        self.report["baselinePackageSha256"] = json!(digest(&baseline)?);
        self.report["stage"] = json!("official-msix");
        let package = powershell(
            include_str!("package.ps1"),
            &json!({"url":OFFICIAL_URL,"work":self.work}),
        )?;
        self.official = Some(serde_json::from_value(package.clone())?);
        let official = self.official.as_ref().unwrap();
        self.report["officialApplicationId"] = package["applicationId"].clone();
        self.report["officialVersion"] = package["version"].clone();
        self.report["officialSha256"] = package["sha256"].clone();
        self.report["signature"] = package["signature"].clone();
        self.report["registeredPackageInstalled"] = json!(true);
        self.report["stage"] = json!("isolated-launch");
        let app = &official.application;
        ensure!(owner::absent(app)?, "Official desktop already running");
        self.profile = Some(Profile::create(self.work, &official.runtime)?);
        let profile = self.profile.as_mut().unwrap();
        let mut launch = Command::new(app);
        launch
            .current_dir(&profile.home)
            .env("CODEX_HOME", &profile.home)
            .env_remove("GH_TOKEN")
            .env_remove("OPENAI_API_KEY")
            .env_remove("CODEX_API_KEY")
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::null());
        #[cfg(windows)]
        std::os::windows::process::CommandExt::creation_flags(&mut launch, 0x200);
        let _process = launch
            .spawn()
            .context("Launch registered official GUI with isolated CODEX_HOME")?;
        self.may_quit = true;
        let first = owner::ready(app)?;
        self.report["syntheticAuthOnly"] = json!(true);
        self.report["stage"] = json!("baseline-install");
        let dir = &self.distribution;
        let worker = install_gateway_with(&baseline, dir, &runner, require_hosted_windows)?;
        let mut old = Gateway::start(
            &worker,
            &profile.data,
            &self.work.join("gateway-stderr.log"),
        )?;
        old.configure(app)?;
        first.workbench(app, &unique_file(dir, "codex-quit-helper.exe")?, true)?;
        profile.settle()?;
        self.report["configBaselineStableSeconds"] = json!(10);
        self.report["stage"] = json!("baseline-initialize");
        let original = owner::ready(app)?;
        first.same_main(&original)?;
        profile.check(false, None, app)?;
        self.may_quit = false;
        let mut state = old.initialize(false)?;
        if unavailable(&state) {
            profile.check(true, None, app)?;
            original.recheck(app)?;
            state = old.initialize(true)?;
        }
        // Preview 3 may fail its final handshake. It must still have created a
        // real, live adapter for the upgrade to be meaningful.
        self.report["baselineInitialization"] = state;
        let retained = owner::ready(app)?;
        let original_record = retained.verify_record(profile, official)?;
        self.may_quit = true;
        profile.check(false, Some(dir), app)?;
        let saved = profile.retained()?;
        old.close()?;
        self.report["stage"] = json!("in-place-upgrade");
        ensure!(
            self.report["gatewayPackageSha256"] == digest(&candidate)?,
            "Candidate changed before install"
        );
        let updated = install_gateway_with(&candidate, dir, &runner, require_hosted_windows)?;
        assert_retained(&saved)?;
        ensure!(
            retained.verify_record(profile, official)? == original_record,
            "Upgrade replaced retained adapter"
        );
        self.report["preview3Upgrade"] = json!({"realInstallers":true,"sameInstallation":true,"retainedOldAdapter":true,"profileFilesUnchanged":saved.len()});
        let mut gateway = Gateway::start(
            &updated,
            &profile.data,
            &self.work.join("upgraded-gateway-stderr.log"),
        )?;
        let quit = unique_file(dir, "codex-quit-helper.exe")?;
        let mut prior = retained;
        for attempt in 0..2 {
            self.report["stage"] = json!(if attempt == 0 {
                "upgrade-initialize"
            } else {
                "repeat-initialize"
            });
            prior.workbench(app, &quit, false)?;
            let before = owner::ready(app)?;
            prior.same_main(&before)?;
            profile.check(false, Some(dir), app)?;
            self.may_quit = false;
            let mut state = gateway.initialize(false)?;
            let acknowledged = unavailable(&state);
            self.report["initializationStates"]
                .as_array_mut()
                .unwrap()
                .push(state.clone());
            if acknowledged {
                let additions = profile.check(attempt == 0, Some(dir), app)?;
                self.report["nativeFirstRunAdditions"] = json!(additions);
                before.recheck(app)?;
                state = gateway.initialize(true)?;
                self.report["initializationStates"]
                    .as_array_mut()
                    .unwrap()
                    .push(state.clone());
            }
            ensure!(
                state["phase"] == "complete" && state["taskStateUnavailable"] == false,
                "Packaged initialization failed"
            );
            let after = owner::ready(app)?;
            after.workbench(app, &quit, false)?;
            let ready = owner::ready(app)?;
            after.same_main(&ready)?;
            let turnover = before.replacement(&ready)?;
            ready.verify_record(profile, official)?;
            self.may_quit = true;
            let changes = profile.check(false, Some(dir), app)?;
            self.report["processReplacement"]
                .as_array_mut()
                .unwrap()
                .push(turnover);
            self.report["checks"].as_array_mut().unwrap().push(json!({"normalQuit":true,"newNativeOwner":true,
                "nativeConnection":true,"packagedNativeHandshake":true,"liveNativeOwnerRecord":true,
                "nativeUiReady":true,"unavailableStateExplicitlyConfirmed":acknowledged,"nativeRuntimeConfigChanges":changes}));
            prior = ready;
        }
        gateway.close()?;
        profile.check(false, Some(dir), app)?;
        self.report["stage"] = json!("cleanup");
        Ok(())
    }

    fn cleanup(&mut self) -> Result<()> {
        let Some(official) = &self.official else {
            return Ok(());
        };
        let app = &official.application;
        let stopped = (|| -> Result<()> {
            if self.may_quit && !owner::absent(app)? {
                let helper = self.root.join("dist/client-helpers/codex-quit-helper.exe");
                owner::ready(app)?.normal_quit(app, &helper)?;
            }
            ensure!(owner::absent(app)?, "Official app still running");
            Ok(())
        })();
        self.report["cleanupNormalQuit"] = json!(stopped.is_ok());
        let environment = powershell(
            r#"
            $value=[Environment]::GetEnvironmentVariable('CODEX_CLI_PATH','User')
            if ($value) {
                $gui=Join-Path $params.work 'home\bridge-desktop-runtime\records\gui'
                $parent=Split-Path $value
                if ((Split-Path $value -Leaf) -ne 'codex-launcher.exe' -or (Split-Path $parent) -ne $gui -or
                    (Split-Path $parent -Leaf) -cnotmatch '^[0-9a-f]{64}$' -or (Get-FileHash -LiteralPath $value).Hash -ne (Split-Path $parent -Leaf)) {
                    throw 'Unexpected launch environment'
                }
                [Environment]::SetEnvironmentVariable('CODEX_CLI_PATH',$null,'User')
            }
            'true'"#,
            &json!({"work":self.work}),
        );
        let observer = self
            .profile
            .as_mut()
            .map(|p| p.finish(&mut self.report))
            .transpose();
        stopped?;
        powershell(
            r#"
            $current=@(Get-AppxPackage -Name OpenAI.Codex)
            if ($current.Count -ne 1 -or $current[0].PackageFullName -cne $params.name) { throw 'Test registration changed' }
            Remove-AppxPackage -Package $current[0].PackageFullName
            if (Get-AppxPackage -Name OpenAI.Codex) { throw 'Failed to remove registered test package' }
            'true'"#,
            &json!({"name":official.package}),
        )?;
        self.report["testPackageRemoved"] = json!(true);
        environment?;
        observer?;
        Ok(())
    }
}

fn unavailable(state: &Value) -> bool {
    state["phase"] == "failed" && state["taskStateUnavailable"] == true
}

pub(super) fn run(root: &Path, work: &Path) -> Result<()> {
    let mut acceptance = Acceptance {
        root,
        work,
        distribution: work.join("gateway-package"),
        official: None,
        profile: None,
        may_quit: false,
        report: json!({"ok":false,"stage":"provenance","baseline":BASELINE,"officialDownload":OFFICIAL_URL,
            "accountImported":false,"checks":[],"processReplacement":[],"initializationStates":[]}),
    };
    let result = acceptance.execute();
    let cleanup = acceptance.cleanup();
    let report = &mut acceptance.report;
    if result.is_ok() && cleanup.is_ok() {
        report["ok"] = json!(true);
        report["stage"] = json!("complete");
        report["modelMessages"] = json!(0);
    } else {
        report["error"] = json!(format!(
            "Acceptance failed at {}",
            report["stage"].as_str().unwrap_or("unknown")
        ));
        report["cleanupFailed"] = json!(cleanup.is_err());
    }
    let body = serde_json::to_string_pretty(&report)?;
    fs::write(work.join("result.json"), format!("{body}\n"))?;
    println!("{body}");
    result.and(cleanup)
}
