//! Run the same test in a temporary profile with a synthetic native service.
//! Both hosts use the real OS process, installation and socket ownership checks.
use anyhow::{Context, Result, ensure};
use serde_json::{Value, json};
use sha2::{Digest, Sha512};
use std::{
    env, fs,
    io::{BufRead, BufReader, Read, Write},
    net::TcpListener,
    path::PathBuf,
    process::Command,
    thread,
    time::{Duration, UNIX_EPOCH},
};

pub struct Fixture {
    pub home: PathBuf,
    pub id: String,
    hub: PathBuf,
    listener: TcpListener,
}

impl Fixture {
    pub fn start() -> Result<Option<Self>> {
        Self::start_in_profile(false)
    }

    pub fn start_in_profile(browser: bool) -> Result<Option<Self>> {
        let exe = env::current_exe()?;
        if exe.file_stem().and_then(|s| s.to_str()) != Some("agy") {
            let root = tempfile::tempdir()?;
            let home = root.path().canonicalize()?;
            let bin = home.join(".gemini/bin");
            fs::create_dir_all(&bin)?;
            let image = bin.join(format!("agy{}", env::consts::EXE_SUFFIX));
            fs::copy(&exe, &image)?;
            let info = image.metadata()?;
            let mut digest = Sha512::new();
            std::io::copy(&mut fs::File::open(&image)?, &mut digest)?;
            fs::write(bin.join("agy.version.json"),json!({"schemaVersion":1,"size":info.len(),"ino":0,
                "releaseBaseUrl":"https://storage.googleapis.com/antigravity-public/antigravity-cli",
                "mtimeMs":info.modified()?.duration_since(UNIX_EPOCH)?.as_millis(),"sha512":hex::encode(digest.finalize())}).to_string())?;
            let current = thread::current();
            let mut command = Command::new(image);
            if browser {
                command.arg("--ignored");
            }
            command
                .args([
                    "--exact",
                    "--nocapture",
                    "--",
                    current.name().context("missing test name")?,
                    "--app_data_dir=antigravity",
                ])
                .env("HOME", &home)
                .env("USERPROFILE", &home)
                .env("APPDATA", &home)
                .env("CMB_SYNTHETIC_AGY_HOME", &home);
            if browser {
                ensure!(command.status()?.success(), "native browser fixture failed");
                return Ok(None);
            }
            let result = command.output()?;
            ensure!(
                result.status.success()
                    && String::from_utf8_lossy(&result.stdout).contains("1 passed"),
                "{}\n{}",
                String::from_utf8_lossy(&result.stdout),
                String::from_utf8_lossy(&result.stderr)
            );
            return Ok(None);
        }
        let home =
            PathBuf::from(env::var_os("CMB_SYNTHETIC_AGY_HOME").context("missing test profile")?);
        ensure!(
            env::home_dir().as_ref() == Some(&home)
                && exe.canonicalize()?.starts_with(home.join(".gemini/bin"))
        );
        let folder = home.join(".gemini/antigravity");
        fs::create_dir_all(folder.join("daemon"))?;
        let hub = folder.join("daemon/hub_fixture.json");
        let listener = TcpListener::bind((std::net::Ipv4Addr::LOCALHOST, 0))?;
        let port = listener.local_addr()?.port();
        fs::write(
            &hub,
            json!({"pid":std::process::id(),"httpPort":1,"csrfToken":"only-for-synthetic-test"})
                .to_string(),
        )?;
        fs::write(
            folder.join("cli.log"),
            format!("Language server listening on random port at {port} for local HTTP\n"),
        )?;
        let logs = folder.join("brain/12345678-1234-4234-9234-123456789012/.system_generated/logs");
        fs::create_dir_all(&logs)?;
        fs::write(
            logs.join("transcript.jsonl"),
            json!({"type":"USER_INPUT","content":"Fixture"}).to_string(),
        )?;
        rusqlite::Connection::open(folder.join("conversation_summaries.db"))?.execute_batch(
            "CREATE TABLE conversation_summaries(conversation_id,title,preview,last_modified_time,workspace_uris,source,step_count,nesting_depth,parent_conversation_id,not_fully_idle,status);
            INSERT INTO conversation_summaries VALUES ('12345678-1234-4234-9234-123456789012','Fixture','',1,'','CORTEX_TRAJECTORY_SOURCE_CLI',3,0,NULL,0,'CASCADE_RUN_STATUS_IDLE');")?;
        let id = uuid::Uuid::new_v5(
            &uuid::Uuid::NAMESPACE_URL,
            b"antigravity:app:12345678-1234-4234-9234-123456789012",
        )
        .to_string();
        Ok(Some(Self {
            home,
            id,
            hub,
            listener,
        }))
    }

    pub fn serve(&self, rotate: bool) -> Result<thread::JoinHandle<()>> {
        let hub = self.hub.clone();
        self.serve_requests(1,move |method,body| {
            assert_eq!(method,"GetUserStatus");
            assert_eq!(body,json!({}));
            if rotate { fs::remove_file(&hub).unwrap(); }
            json!({"userStatus":{"email":"private@example.invalid","private":"never-export","cascadeModelConfigData":{
                "clientModelConfigs":[{"modelId":"fixture-model","label":"Fixture Model","modelOrAlias":{"model":"MODEL_FIXTURE"}}]}}})
        })
    }

    pub fn serve_requests(
        &self,
        count: usize,
        mut handler: impl FnMut(&str, Value) -> Value + Send + 'static,
    ) -> Result<thread::JoinHandle<()>> {
        let listener = self.listener.try_clone()?;
        listener.set_nonblocking(true)?;
        Ok(thread::spawn(move || {
            for _ in 0..count {
                let deadline = std::time::Instant::now() + Duration::from_secs(15);
                let mut stream = loop {
                    match listener.accept() {
                        Ok((stream, _)) => break stream,
                        Err(error)
                            if error.kind() == std::io::ErrorKind::WouldBlock
                                && std::time::Instant::now() < deadline =>
                        {
                            thread::sleep(Duration::from_millis(10))
                        }
                        Err(error) => panic!("native test request missing: {error}"),
                    }
                };
                stream.set_nonblocking(false).unwrap();
                stream
                    .set_read_timeout(Some(Duration::from_secs(5)))
                    .unwrap();
                let mut input = BufReader::new(&stream);
                let mut lines = Vec::new();
                while lines.len() < 32 {
                    let mut line = String::new();
                    assert_ne!(input.read_line(&mut line).unwrap(), 0);
                    if line == "\r\n" {
                        break;
                    }
                    lines.push(line.trim().to_string());
                }
                let method = lines[0]
                    .strip_prefix("POST /exa.language_server_pb.LanguageServerService/")
                    .unwrap()
                    .strip_suffix(" HTTP/1.1")
                    .unwrap();
                assert!(lines.iter().any(|s| {
                    s.eq_ignore_ascii_case("x-codeium-csrf-token: only-for-synthetic-test")
                }));
                let length: usize = lines
                    .iter()
                    .find_map(|line| {
                        line.to_ascii_lowercase()
                            .strip_prefix("content-length: ")?
                            .parse()
                            .ok()
                    })
                    .unwrap();
                assert!(length < 65536);
                let mut body = vec![0; length];
                input.read_exact(&mut body).unwrap();
                let result = handler(method, serde_json::from_slice(&body).unwrap());
                if result.is_null() {
                    continue;
                }
                let data = result.to_string();
                write!(stream,"HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{data}",data.len()).unwrap();
            }
        }))
    }
}

pub fn check_catalog(catalog: &Value) {
    assert_eq!(catalog["models"][0]["id"], "fixture-model");
    assert_eq!(catalog["cache"]["surface"], "app");
    for private in [
        "private@",
        "never-export",
        "only-for-synthetic-test",
        "csrfToken",
        "userStatus",
    ] {
        assert!(!catalog.to_string().contains(private));
    }
}
