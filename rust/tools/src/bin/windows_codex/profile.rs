use super::*;
use std::{
    io::{Read, Write},
    net::{TcpListener, TcpStream},
    sync::{
        Arc,
        atomic::{AtomicBool, AtomicUsize, Ordering},
    },
};

// The hosted profile has no real credential. Observe requests without logging
// headers or bodies. Anything other than a GET is a failed acceptance run.
pub(super) struct Profile {
    pub home: PathBuf,
    pub data: PathBuf,
    pub records: PathBuf,
    endpoint: String,
    requests: Arc<AtomicUsize>,
    stop: Arc<AtomicBool>,
    server: Option<thread::JoinHandle<Result<()>>>,
    baseline: Option<Snapshot>,
}

#[derive(PartialEq)]
struct Snapshot {
    auth: Vec<u8>,
    config: Vec<u8>,
}

fn respond(mut stream: TcpStream, requests: &AtomicUsize) -> Result<()> {
    stream.set_read_timeout(Some(Duration::from_secs(2)))?;
    let mut method = [0; 4];
    if stream.read_exact(&mut method).is_err() || &method != b"GET " {
        requests.fetch_add(1, Ordering::SeqCst);
    }
    stream
        .write_all(b"HTTP/1.1 404 Not Found\r\nContent-Length: 0\r\nConnection: close\r\n\r\n")?;
    Ok(())
}

fn parse_toml(bytes: &[u8]) -> Result<Value> {
    toml::from_str(std::str::from_utf8(bytes)?)
        .map_err(|_| anyhow::anyhow!("Malformed isolated config"))
}

fn fake_auth() -> Value {
    json!({"OPENAI_API_KEY":"isolated-acceptance-not-a-real-key"})
}

impl Profile {
    pub fn create(work: &Path, runtime: &Path) -> Result<Self> {
        let home = work.join("home");
        let data = work.join("gateway");
        fs::create_dir(&home)?;
        fs::create_dir(&data)?;
        let listener = TcpListener::bind((std::net::Ipv4Addr::LOCALHOST, 0))?;
        listener.set_nonblocking(true)?;
        let endpoint = format!("http://{}/v1", listener.local_addr()?);
        fs::write(home.join("auth.json"), serde_json::to_vec(&fake_auth())?)?;
        fs::write(
            home.join("config.toml"),
            format!(
                r#"model_provider = "isolated_acceptance"
cli_auth_credentials_store = "file"
[model_providers.isolated_acceptance]
name = "Isolated acceptance"
base_url = "{endpoint}"
wire_api = "responses"
requires_openai_auth = true
"#
            ),
        )?;
        fs::write(
            data.join("desktop.json"),
            serde_json::to_vec(&json!({
                "codexHome":home,"codexBin":runtime,"autoStart":false,"lan":false,"tunnel":false,"connections":[]
            }))?,
        )?;
        let requests = Arc::new(AtomicUsize::new(0));
        let count = requests.clone();
        let stop = Arc::new(AtomicBool::new(false));
        let shutdown = stop.clone();
        let server = thread::spawn(move || {
            loop {
                match listener.accept() {
                    Ok((stream, _)) => respond(stream, &count)?,
                    Err(e) if e.kind() == std::io::ErrorKind::WouldBlock => {
                        if shutdown.load(Ordering::SeqCst) {
                            return Ok(());
                        }
                        thread::sleep(Duration::from_millis(20));
                    }
                    Err(e) => return Err(e.into()),
                }
            }
        });
        Ok(Self {
            records: home.join("bridge-desktop-runtime/records"),
            home,
            data,
            endpoint,
            requests,
            stop,
            server: Some(server),
            baseline: None,
        })
    }

    fn read(&self) -> Result<Snapshot> {
        let snapshot = Snapshot {
            auth: fs::read(self.home.join("auth.json"))?,
            config: fs::read(self.home.join("config.toml"))?,
        };
        let auth: Value = serde_json::from_slice(&snapshot.auth)?;
        let config = parse_toml(&snapshot.config)?;
        let provider = &config["model_providers"]["isolated_acceptance"];
        ensure!(
            auth["OPENAI_API_KEY"] == fake_auth()["OPENAI_API_KEY"]
                && auth["tokens"].is_null()
                && config["model_provider"] == "isolated_acceptance"
                && provider["base_url"] == self.endpoint
                && provider["wire_api"] == "responses"
                && provider["requires_openai_auth"] == true,
            "Isolated account or provider changed"
        );
        ensure!(
            self.requests.load(Ordering::SeqCst) == 0
                && self.server.as_ref().is_some_and(|s| !s.is_finished()),
            "Isolated API received a write or stopped"
        );
        for name in ["sessions", "archived_sessions"] {
            ensure!(
                files_named(&self.home.join(name), |name| name.ends_with(".jsonl"))?.is_empty(),
                "Unexpected session in isolated profile"
            );
        }
        Ok(snapshot)
    }

    pub fn settle(&mut self) -> Result<()> {
        let mut snapshot = self.read()?;
        let mut since = Instant::now();
        let deadline = since + Duration::from_secs(30);
        while since.elapsed() < Duration::from_secs(10) {
            ensure!(Instant::now() < deadline, "Native config did not settle");
            thread::sleep(Duration::from_secs(1));
            let next = self.read()?;
            if next != snapshot {
                snapshot = next;
                since = Instant::now();
            }
        }
        self.baseline = Some(snapshot);
        Ok(())
    }

    pub fn check(
        &mut self,
        allow_bootstrap: bool,
        packaged: Option<&Path>,
        app: &Path,
    ) -> Result<Vec<String>> {
        let current = self.read()?;
        let before = self
            .baseline
            .as_ref()
            .context("Missing stable configuration")?;
        ensure!(current.auth == before.auth, "Isolated auth changed");
        if current.config == before.config {
            return Ok(vec![]);
        }
        let old = parse_toml(&before.config)?;
        let new = parse_toml(&current.config)?;
        let changes = if allow_bootstrap {
            native_bootstrap_additions(&old, &new)?
        } else {
            let directory = packaged.context("User configuration changed before initialization")?;
            let launch = read_json(&self.records.join("ordinary-launch.json"))?;
            let path = Path::new(
                launch["dispatcher"]
                    .as_str()
                    .context("Missing dispatcher")?,
            );
            let helper = unique_file(directory, "codex-launcher.exe")?;
            let expected = self
                .records
                .join("gui")
                .join(digest(&helper)?)
                .join("codex-launcher.exe");
            ensure!(
                same_file(&self.home, &launch["home"])?
                    && same_file(app, &launch["application"])?
                    && path == expected
                    && digest(path)? == digest(&helper)?,
                "Unverified native launcher"
            );
            preserved_user_configuration(&old, &new, path)?
        };
        self.baseline = Some(current);
        Ok(changes)
    }

    pub fn retained(&self) -> Result<Vec<(PathBuf, Vec<u8>)>> {
        [
            self.home.join("auth.json"),
            self.home.join("config.toml"),
            self.data.join("desktop.json"),
            self.records.join("settings.json"),
            self.records.join("active.json"),
        ]
        .into_iter()
        .map(|path| Ok((path.clone(), fs::read(path)?)))
        .collect()
    }

    pub fn finish(&mut self, report: &mut Value) -> Result<()> {
        self.stop.store(true, Ordering::SeqCst);
        if let Some(server) = self.server.take() {
            let result = server
                .join()
                .map_err(|_| anyhow::anyhow!("Isolated API observer failed"))?;
            let writes = self.requests.load(Ordering::SeqCst);
            report["syntheticApiPosts"] = json!(writes);
            result?;
            ensure!(writes == 0, "Model API request observed");
        }
        Ok(())
    }
}

impl Drop for Profile {
    fn drop(&mut self) {
        let _ = self.finish(&mut json!({}));
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn profile_requires_exact_bytes_and_a_quiet_local_provider() -> Result<()> {
        let dir = tempfile::tempdir()?;
        let mut profile = Profile::create(dir.path(), Path::new("codex.exe"))?;
        profile.baseline = Some(profile.read()?);
        let config = profile.home.join("config.toml");
        let mut updated = fs::read_to_string(&config)?;
        updated.push_str("\n[plugins.\"pdf@openai-primary-runtime\"]\nenabled = true\n");
        fs::write(&config, &updated)?;
        let app = Path::new("fixture.exe");
        assert!(profile.check(false, None, app).is_err());
        assert_eq!(profile.check(true, None, app)?.len(), 1);
        fs::write(&config, updated.replace("127.0.0.1", "example.invalid"))?;
        assert!(profile.read().is_err());
        fs::write(&config, updated)?;
        let sessions = profile.home.join("sessions");
        fs::create_dir(&sessions)?;
        fs::write(sessions.join("thread.jsonl"), [])?;
        assert!(profile.check(false, None, app).is_err());
        fs::remove_file(sessions.join("thread.jsonl"))?;
        let mut stream = TcpStream::connect(
            profile
                .endpoint
                .trim_start_matches("http://")
                .trim_end_matches("/v1"),
        )?;
        stream.write_all(b"POST /v1/responses HTTP/1.1\r\n\r\n")?;
        let mut report = json!({});
        assert!(profile.finish(&mut report).is_err());
        assert_eq!(report["syntheticApiPosts"], 1);
        Ok(())
    }
}
