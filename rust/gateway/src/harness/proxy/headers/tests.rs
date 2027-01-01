use super::*;
use axum::body::Body;

#[test]
fn mounted_urls_cannot_switch_origin_or_supply_launch_credentials() -> Result<()> {
    for path in [
        "//host",
        "/%2fhost",
        "/a/%2E%2e/other",
        "/%252e%252e/",
        "/a%5Cb",
        "/a%00b",
        "/?%74oken=other",
    ] {
        let request = hyper::Request::get(format!("/harness{path}")).body(Body::empty())?;
        assert!(target(&request).is_err(), "{path}");
    }
    for path in [
        "http://127.0.0.1:99/",
        "//example.org",
        "https://example.org/",
        "../other",
        "%2e%2e/other",
        "login%5c..",
        "javascript:void(0)",
    ] {
        assert!(location(path, 88).is_err(), "{path}");
    }
    assert_eq!(
        location("http://127.0.0.1:88/a?next=1#mark", 88)?,
        "/harness/a?next=1#mark"
    );
    assert_eq!(location("asset.js", 88)?, "asset.js");
    Ok(())
}

#[test]
fn request_and_response_headers_are_isolated() -> Result<()> {
    let request = hyper::Request::post("/harness/upload?q=1")
        .header("host", "localhost:9922")
        .header("authorization", "test")
        .header("cookie", "bridge=private")
        .header("x-csrf-token", "private")
        .header("forwarded", "for=unknown")
        .header("x-forwarded-for", "unknown")
        .header("referer", "http://localhost:9922/")
        .header("content-type", "image/png")
        .header("content-length", "5")
        .header("connection", "Content-Length,User-Agent")
        .header("user-agent", "example")
        .body(Body::from("hello"))?;
    let uri = target(&request)?;
    let forwarded = upstream(&request.into_parts().0, uri, 88)?;
    assert_eq!(forwarded.uri(), "/upload?q=1");
    let headers = forwarded.headers();
    for key in [
        "cookie",
        "x-csrf-token",
        "authorization",
        "referer",
        "forwarded",
        "x-forwarded-for",
        "user-agent",
    ] {
        assert!(!headers.contains_key(key));
    }
    assert_eq!(headers["content-length"], "5");
    assert_eq!(headers["content-type"], "image/png");
    assert_eq!(headers["origin"], "http://127.0.0.1:88");
    let mut source = HeaderMap::new();
    source.insert(header::LOCATION, "/next".parse()?);
    source.insert(
        header::SET_COOKIE,
        "dsh-auth-fixture=private; Path=/; HttpOnly".parse()?,
    );
    source.insert(header::ACCESS_CONTROL_ALLOW_ORIGIN, "*".parse()?);
    let public = outgoing(&source, 88, false)?;
    assert_eq!(public.len(), 1);
    assert_eq!(public["location"], "/harness/next");
    assert!(login(&source).is_err());
    source.insert(header::LOCATION, "./".parse()?);
    let cookie = login(&source)?.cookie;
    assert!(cookie.is_sensitive());
    assert_eq!(cookie, "dsh-auth-fixture=private");
    source.append(header::SET_COOKIE, "other=test".parse()?);
    assert!(login(&source).is_err());
    Ok(())
}

#[test]
fn only_official_mux_upgrades_and_bounded_uploads_are_admitted() -> Result<()> {
    for (name, value) in [
        ("transfer-encoding", "chunked"),
        ("content-length", "314572801"),
        ("content-length", "-1"),
    ] {
        let request = hyper::Request::post("/harness/upload")
            .header(name, value)
            .body(Body::empty())?;
        assert!(target(&request).is_err());
    }
    let handshake = |path: &str| {
        hyper::Request::get(path)
            .header("connection", "Upgrade")
            .header("upgrade", "websocket")
            .header("sec-websocket-version", "13")
            .header("sec-websocket-key", STANDARD.encode([4; 16]))
            .body(Body::empty())
    };
    assert!(target(&handshake("/harness/api/other")?).is_err());
    let mut request = handshake("/harness/api/remote.mux")?;
    assert_eq!(target(&request)?, "/api/remote.mux");
    request
        .headers_mut()
        .insert(header::CONTENT_LENGTH, "1".parse()?);
    assert!(target(&request).is_err());
    Ok(())
}

#[test]
fn index_preserves_inline_bootstrap_and_credentialed_manifest() -> Result<()> {
    let (html, policy) = index(
        r#"<link crossorigin="anonymous" rel="manifest" href="manifest.json"><script>run()</script>"#,
        "http://127.0.0.1:8123",
    )?;
    assert_eq!(html.matches("crossorigin").count(), 1);
    assert!(html.contains(r#"crossorigin="use-credentials""#));
    let scripts = policy
        .to_str()?
        .split(';')
        .find(|p| p.contains("script-src"))
        .unwrap();
    assert!(scripts.contains("'sha256-"));
    assert!(scripts.contains("http://127.0.0.1:8123/harness/ 'unsafe-eval'"));
    assert!(!policy.to_str()?.contains("'self'"));
    assert!(
        policy
            .to_str()?
            .contains("base-uri http://127.0.0.1:8123/harness/")
    );
    assert!(
        policy
            .to_str()?
            .contains("ws://127.0.0.1:8123/harness/api/remote.mux;")
    );
    assert!(!scripts.contains("unsafe-inline"));
    Ok(())
}
