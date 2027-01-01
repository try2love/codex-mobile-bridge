#[allow(dead_code)]
#[path = "common.rs"]
mod common;
mod notifications;
use anyhow::{Context, Result, ensure};
use common::{find_jdk, root, run};
use serde_json::Value;
use sha2::{Digest, Sha256};
use std::{
    env,
    fmt::Write,
    fs,
    path::{Path, PathBuf},
    process::Command,
};

const PACKAGE: &str = "io.github.try2love.codexbridge";
fn cloud_cache(src: &str) -> Result<String> {
    let src = src.replace("\r\n", "\n");
    let mut methods = String::new();
    for signature in [
        " private static boolean same(",
        " private boolean currentOnUiThread(",
        " private OfflineArchive.Account previewAccount(",
    ] {
        let pos = src
            .find(signature)
            .with_context(|| format!("missing {signature}"))?;
        let brace = pos + src[pos..].find('{').context("missing method body")?;
        let mut depth = 0;
        let end = src[brace..]
            .char_indices()
            .find_map(|(i, ch)| {
                match ch {
                    '{' => depth += 1,
                    '}' => depth -= 1,
                    _ => {}
                };
                (depth == 0).then_some(brace + i + 1)
            })
            .context("unclosed method")?;
        writeln!(methods, "{}", &src[pos..end])?;
    }
    let a = src
        .find("   String type=command.getString(\"type\")")
        .context("missing command")?;
    let b = a + src[a..]
        .find("   JSONObject result;")
        .context("missing command boundary")?;
    Ok(include_str!("CloudCacheTests.java.in")
        .replace("METHODS", &methods)
        .replace("ACTION", &src[a..b]))
}
fn dsh(input: &str) -> Result<String> {
    #[derive(serde::Deserialize)]
    struct Cases {
        accepted: Vec<(String, String)>,
        rejected: Vec<String>,
    }
    let cases: Cases = serde_json::from_str(input)?;
    ensure!(
        !cases.accepted.is_empty() && !cases.rejected.is_empty(),
        "missing DSH cases"
    );
    let mut java = format!(
        "import {PACKAGE}.*;\nclass DshURLTests {{ public static void main(String[] args)throws Exception {{\n"
    );
    for (value, expected) in cases.accepted {
        let (value, expected) = (
            serde_json::to_string(&value)?,
            serde_json::to_string(&expected)?,
        );
        writeln!(
            java,
            r#"if(!DshMobileURL.connection({value}).equals({expected}))throw new AssertionError("URL preservation");
if(DshMobileURL.display({value}).matches(".*[?#].*"))throw new AssertionError("credential disclosure");"#
        )?;
    }
    for value in cases.rejected {
        writeln!(
            java,
            "try{{DshMobileURL.connection({});throw new AssertionError(\"invalid URL accepted\");}}catch(Exception expected){{}}",
            serde_json::to_string(&value)?
        )?;
    }
    java.push_str(r#"String base="https://dsh.example/?auth=secret";
if(!DshMobileURL.sameOrigin("https://dsh.example:443/chat",base))throw new AssertionError();
for(String value:new String[]{"https://dsh.example:444/chat","https://dsh.example.evil/","https://user@dsh.example/"})if(DshMobileURL.sameOrigin(value,base))throw new AssertionError();
try{GatewayURL.connection(base);throw new AssertionError("Bridge boundary changed");}catch(Exception expected){}
System.out.println("Java DSH Mobile: full link preservation, credential redaction, transport and origin boundaries passed");}}"#);
    Ok(java)
}
fn verify(jar: &Path) -> Result<()> {
    let deps: Value =
        serde_json::from_slice(&fs::read(root().join("scripts/build-dependencies.json"))?)?;
    let expected = deps["android-test-json"]["sha256"]
        .as_str()
        .context("android-test-json pin missing")?;
    ensure!(
        hex::encode(Sha256::digest(fs::read(jar)?)) == expected,
        "android-test-json SHA-256 mismatch"
    );
    Ok(())
}
fn json_jar(reach: bool) -> Result<PathBuf> {
    let dir = root().join(".tmp/mobile-tools");
    let jar = dir.join("json-20240303.jar");
    if !jar.exists() && reach {
        fs::create_dir_all(&dir)?;
        let deps: Value =
            serde_json::from_slice(&fs::read(root().join("scripts/build-dependencies.json"))?)?;
        let tmp = tempfile::NamedTempFile::new_in(&dir)?;
        run(Command::new("curl")
            .args(["--fail", "--location", "--proto", "=https", "--output"])
            .arg(tmp.path())
            .arg(
                deps["android-test-json"]["url"]
                    .as_str()
                    .context("missing dependency URL")?,
            ))?;
        verify(tmp.path())?;
        tmp.persist_noclobber(&jar)?;
    }
    ensure!(
        jar.is_file(),
        "prepare the pinned JSON jar with test-mobile-events first"
    );
    verify(&jar)?;
    Ok(jar)
}
pub fn main_for(name: &str) -> Result<()> {
    let root = root();
    let src = root.join("mobile/android/src/io/github/try2love/codexbridge");
    let tests = root.join("mobile/tests");
    let tmp = root.join(".tmp");
    fs::create_dir_all(&tmp)?;
    let temp = tempfile::Builder::new().prefix(name).tempdir_in(&tmp)?;
    let work = temp.path();
    if env::args()
        .skip(1)
        .any(|a| matches!(a.as_str(), "--help" | "-h"))
    {
        println!("{name}");
        return Ok(());
    }
    let mut jdk = env::var_os("JAVA_HOME")
        .filter(|s| !s.is_empty())
        .map(PathBuf::from);
    let mut files = Vec::new();
    let mut cp = vec![work.to_owned()];
    let mut fixture = |path: &str, content: &str| -> Result<()> {
        let p = work.join(path);
        fs::create_dir_all(p.parent().unwrap())?;
        fs::write(&p, content)?;
        files.push(p);
        Ok(())
    };
    let main = match name {
        "test-android-cloud-cache" => {
            fixture(
                "CloudCacheTests.java",
                &cloud_cache(&fs::read_to_string(src.join("OfflineBridge.java"))?)?,
            )?;
            files.extend([
                src.join("GatewayURL.java"),
                src.join("CloudDownloadGrant.java"),
            ]);
            ensure!(jdk.is_some(), "JAVA_HOME required");
            cp.push(
                env::var_os("BRIDGE_MOBILE_JSON_JAR")
                    .filter(|s| !s.is_empty())
                    .context("BRIDGE_MOBILE_JSON_JAR required")?
                    .into(),
            );
            format!("{PACKAGE}.CloudCacheTests")
        }
        "test-android-task-notifications" => {
            cp.push(json_jar(false)?);
            for &(path, body) in notifications::FIXTURES {
                fixture(path, body)?;
            }
            files.extend([
                src.join("TaskNotifications.java"),
                tests.join("TaskNotificationTests.java"),
            ]);
            format!("{PACKAGE}.TaskNotificationTests")
        }
        "test-android-reachability" => {
            cp.push(json_jar(true)?);
            fixture(
                "android/os/SystemClock.java",
                "package android.os;public class SystemClock {public static long elapsedRealtime(){return System.nanoTime()/1000000;}}",
            )?;
            fixture(
                "GatewayProbeTests.java",
                include_str!("GatewayProbeTests.java"),
            )?;
            files.extend([src.join("GatewayURL.java"), src.join("GatewayProbe.java")]);
            format!("{PACKAGE}.GatewayProbeTests")
        }
        "test-dsh-mobile-urls" => {
            fixture(
                "DshURLTests.java",
                &dsh(&fs::read_to_string(
                    tests.join("dsh-mobile-url-cases.json"),
                )?)?,
            )?;
            files.extend([src.join("GatewayURL.java"), src.join("DshMobileURL.java")]);
            if jdk.is_none() {
                jdk = Some(find_jdk(&tmp.join("mobile-tools/jdk"))?)
            }
            "DshURLTests".into()
        }
        _ => anyhow::bail!("unknown test"),
    };
    let tool = |n: &str| {
        Command::new(
            jdk.as_ref()
                .map_or_else(|| PathBuf::from(n), |p| p.join("bin").join(n)),
        )
    };
    let mut javac = tool("javac");
    javac.args(["-encoding", "UTF-8"]);
    if let Some(jar) = cp.get(1) {
        javac.arg("-cp").arg(jar);
    }
    run(javac.arg("-d").arg(work).args(files))?;
    run(tool("java").arg("-cp").arg(env::join_paths(cp)?).arg(main))?;
    if name == "test-dsh-mobile-urls" {
        let swift = root.join("mobile/ios/BridgePreview");
        let exe = work.join("swift-tests");
        run(Command::new("xcrun")
            .args(["swiftc", "-module-cache-path"])
            .arg(work.join("cache"))
            .arg(swift.join("GatewayURL.swift"))
            .arg(swift.join("DshMobileURL.swift"))
            .arg(tests.join("DshMobileURLTests.swift"))
            .arg("-o")
            .arg(&exe))?;
        run(Command::new(exe).arg(tests.join("dsh-mobile-url-cases.json")))?;
    }
    Ok(())
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn production_methods() {
        let java = cloud_cache(
            &fs::read_to_string(
                root().join("mobile/android/src/io/github/try2love/codexbridge/OfflineBridge.java"),
            )
            .unwrap(),
        )
        .unwrap();
        assert!(!java.contains("METHODS") && !java.contains("ACTION"));
        assert!(java.contains("private OfflineArchive.Account previewAccount("));
        assert!(cloud_cache("").is_err());
    }
    #[test]
    fn native_cases() {
        let java = dsh(
            &fs::read_to_string(root().join("mobile/tests/dsh-mobile-url-cases.json")).unwrap(),
        )
        .unwrap();
        assert_eq!(java.matches("URL preservation").count(), 6);
        assert_eq!(java.matches("credential disclosure").count(), 6);
        assert_eq!(java.matches("invalid URL accepted").count(), 12);
        assert!(java.contains("path\\nother") && java.contains("GatewayURL.connection(base)"));
    }
    #[test]
    fn corrupt_dependency() {
        let tmp = root().join(".tmp");
        fs::create_dir_all(&tmp).unwrap();
        let f = tempfile::NamedTempFile::new_in(tmp).unwrap();
        assert!(
            verify(f.path())
                .unwrap_err()
                .to_string()
                .contains("SHA-256 mismatch")
        );
    }
    #[test]
    fn service_fixtures() {
        assert_eq!(notifications::FIXTURES.len(), 20);
        assert!(
            notifications::FIXTURES
                .iter()
                .all(|(p, s)| p.ends_with(".java")
                    && s.starts_with("package ")
                    && !p.ends_with("TaskNotifications.java"))
        );
    }
}
