#[allow(dead_code)]
#[path = "../mobile_tests/mod.rs"]
mod mobile_tests;

use anyhow::{Result, anyhow, ensure};
use mobile_tests::support::{
    JavaLookup, ensure_dir, json_quote, path_string, read_text, repo_root, require_tool,
    resolve_java, run_java, run_javac, run_path, write_text,
};
use std::env;

fn main() {
    if let Err(error) = run() {
        eprintln!("test-mobile-urls: {error:#}");
        std::process::exit(1);
    }
}

fn string_value(value: &serde_json::Value, context: &str) -> Result<String> {
    value
        .as_str()
        .map(str::to_owned)
        .ok_or_else(|| anyhow!("{context} must be a JSON string"))
}

fn string_pair(value: &serde_json::Value, context: &str) -> Result<(String, String)> {
    let row = value
        .as_array()
        .ok_or_else(|| anyhow!("{context} must be an array"))?;
    ensure!(row.len() == 2, "{context} must contain two strings");
    Ok((
        string_value(&row[0], context)?,
        string_value(&row[1], context)?,
    ))
}

fn string_triple(value: &serde_json::Value, context: &str) -> Result<(String, String, String)> {
    let row = value
        .as_array()
        .ok_or_else(|| anyhow!("{context} must be an array"))?;
    ensure!(row.len() == 3, "{context} must contain three strings");
    Ok((
        string_value(&row[0], context)?,
        string_value(&row[1], context)?,
        string_value(&row[2], context)?,
    ))
}

fn run() -> Result<()> {
    let root = repo_root();
    let work = root.join(".tmp/mobile-preview/url-tests");
    ensure_dir(&work)?;
    let cases_path = root.join("mobile/tests/url-cases.json");
    let cases: serde_json::Value = serde_json::from_str(&read_text(&cases_path)?)?;
    let accepted = cases
        .get("accepted")
        .and_then(serde_json::Value::as_array)
        .ok_or_else(|| anyhow!("url-cases.json is missing accepted"))?;
    let rejected = cases
        .get("rejected")
        .and_then(serde_json::Value::as_array)
        .ok_or_else(|| anyhow!("url-cases.json is missing rejected"))?;
    let desktop_accepted = cases
        .get("desktopAccepted")
        .and_then(serde_json::Value::as_array)
        .ok_or_else(|| anyhow!("url-cases.json is missing desktopAccepted"))?;
    let desktop_rejected = cases
        .get("desktopRejected")
        .and_then(serde_json::Value::as_array)
        .ok_or_else(|| anyhow!("url-cases.json is missing desktopRejected"))?;

    let mut lines = vec![
        "import io.github.try2love.codexbridge.GatewayURL;".to_owned(),
        "class URLTests { public static void main(String[] args)throws Exception {".to_owned(),
    ];
    for row in accepted {
        let (value, expected) = string_pair(row, "accepted entry")?;
        lines.push(format!(
            "if(!GatewayURL.connection({}).equals({}))throw new AssertionError({});",
            json_quote(&value),
            json_quote(&expected),
            json_quote(&value)
        ));
    }
    for row in rejected {
        let value = string_value(row, "rejected entry")?;
        lines.push(format!(
            "try{{GatewayURL.connection({});throw new AssertionError({});}}catch(Exception expected){{}}",
            json_quote(&value),
            json_quote(&value)
        ));
    }
    lines.extend(
        [
            r###"String base="https://codex.try2love.com";"###,
            r###"if(!GatewayURL.sameOrigin(base+"/api/mobile/events",base))throw new AssertionError();"###,
            r###"for(String value:new String[]{"https://codex.try2love.com.evil.example/","http://codex.try2love.com/","https://user@codex.try2love.com/"})if(GatewayURL.sameOrigin(value,base))throw new AssertionError(value);"###,
            r###"if(!GatewayURL.chat(base,"aaaaaaaa-bbbb-cccc-dddd-eeeeeeeeeeee","my server/~").equals(base+"/#aaaaaaaa-bbbb-cccc-dddd-eeeeeeeeeeee~my%20server%2F%7E"))throw new AssertionError();"###,
            r###"try{GatewayURL.chat(base,"------------------------------------","local");throw new AssertionError();}catch(Exception expected){}"###,
        ]
        .into_iter()
        .map(str::to_owned),
    );
    for row in desktop_accepted {
        let (identifier, host, fragment) = string_triple(row, "desktopAccepted entry")?;
        lines.push(format!(
            r###"if(!GatewayURL.chat(base,{},{}).equals(base+{}))throw new AssertionError("Desktop route mismatch");"###,
            json_quote(&identifier),
            json_quote(&host),
            json_quote(&format!("/{fragment}"))
        ));
    }
    for row in desktop_rejected {
        let (identifier, host) = string_pair(row, "desktopRejected entry")?;
        lines.push(format!(
            r###"try{{GatewayURL.chat(base,{},{});throw new AssertionError("Invalid desktop route accepted");}}catch(Exception expected){{}}"###,
            json_quote(&identifier),
            json_quote(&host)
        ));
    }
    lines.extend(
        [
            r###"try{GatewayURL.chat(base,new String(new char[513]).replace("\u0000","x"),"desktop:claude");throw new AssertionError();}catch(Exception expected){}"###,
            r###"System.out.println("Java: 37 URL and route checks passed");}}"###,
        ]
        .into_iter()
        .map(str::to_owned),
    );
    let generated_java = work.join("URLTests.java");
    write_text(&generated_java, &lines.join("\n"))?;

    let javac = resolve_java(&root, "javac", JavaLookup::JavaHomeElsePathElseLocalTmp)?;
    let java = resolve_java(&root, "java", JavaLookup::JavaHomeElsePathElseLocalTmp)?;
    let android_src = root.join("mobile/android/src/io/github/try2love/codexbridge");
    let sources = vec![
        android_src.join("GatewayURL.java"),
        generated_java,
        root.join("mobile/tests/URLReuseTests.java"),
    ];
    run_javac(&javac, &root, &work, true, None, &sources)?;
    run_java(
        &java,
        &root,
        std::slice::from_ref(&work),
        "URLTests",
        &[],
        &[],
        None,
    )?;
    run_java(
        &java,
        &root,
        std::slice::from_ref(&work),
        "URLReuseTests",
        &[],
        &[],
        None,
    )?;

    if env::args()
        .skip(1)
        .any(|argument| argument == "--android-only")
    {
        return Ok(());
    }

    let xcrun = require_tool("xcrun")?;
    let swift_binary = work.join("swift-tests");
    let swift_args = vec![
        "swiftc".to_owned(),
        "-module-cache-path".to_owned(),
        path_string(&work.join("cache")),
        path_string(&root.join("mobile/ios/BridgePreview/GatewayURL.swift")),
        path_string(&root.join("mobile/tests/URLTests.swift")),
        "-o".to_owned(),
        path_string(&swift_binary),
    ];
    run_path(&xcrun, &root, &swift_args, "xcrun swiftc", None)?;
    run_path(
        &swift_binary,
        &root,
        &[path_string(&cases_path)],
        "iOS URL tests",
        None,
    )?;
    Ok(())
}
