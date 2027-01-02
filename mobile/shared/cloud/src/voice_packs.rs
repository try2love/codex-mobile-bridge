//! Shared, device-local voice library. Native pickers stage a file or a
//! recording/transcript pair under a random token. No page-supplied paths.
mod catalog;
mod collection;
mod download;
#[cfg(cmb_tts)]
mod engine;
mod profile;
#[cfg(any(test, cmb_tts))]
mod prompt;
#[cfg(any(test, cmb_tts))]
mod spoken;
mod tempo;
mod transfer;

use anyhow::{Result, ensure};
use catalog::{BASES, DOWNLOADED};
use profile::Profile;
use serde::Deserialize;
use serde_json::{json, Value};
use std::{
    fs, path::Path,
    sync::{Mutex, atomic::Ordering},
};

// id2speaker from the pinned Kokoro export, in tensor order.
const SPEAKERS: [&str; 103] = [
    "af_maple", "af_sol", "bf_vale", "zf_001", "zf_002", "zf_003", "zf_004", "zf_005",
    "zf_006", "zf_007", "zf_008", "zf_017", "zf_018", "zf_019", "zf_021", "zf_022",
    "zf_023", "zf_024", "zf_026", "zf_027", "zf_028", "zf_032", "zf_036", "zf_038",
    "zf_039", "zf_040", "zf_042", "zf_043", "zf_044", "zf_046", "zf_047", "zf_048",
    "zf_049", "zf_051", "zf_059", "zf_060", "zf_067", "zf_070", "zf_071", "zf_072",
    "zf_073", "zf_074", "zf_075", "zf_076", "zf_077", "zf_078", "zf_079", "zf_083",
    "zf_084", "zf_085", "zf_086", "zf_087", "zf_088", "zf_090", "zf_092", "zf_093",
    "zf_094", "zf_099", "zm_009", "zm_010", "zm_011", "zm_012", "zm_013", "zm_014",
    "zm_015", "zm_016", "zm_020", "zm_025", "zm_029", "zm_030", "zm_031", "zm_033",
    "zm_034", "zm_035", "zm_037", "zm_041", "zm_045", "zm_050", "zm_052", "zm_053",
    "zm_054", "zm_055", "zm_056", "zm_057", "zm_058", "zm_061", "zm_062", "zm_063",
    "zm_064", "zm_065", "zm_066", "zm_068", "zm_069", "zm_080", "zm_081", "zm_082",
    "zm_089", "zm_091", "zm_095", "zm_096", "zm_097", "zm_098", "zm_100",
];
static WRITER: Mutex<()> = Mutex::new(());
static INSTALLING: Mutex<Option<String>> = Mutex::new(None);

#[derive(Deserialize)]
#[serde(tag = "op", rename_all = "lowercase", deny_unknown_fields)]
pub(super) enum Request {
    Library {},
    Progress {},
    Acquire { base: String, token: Option<String> },
    Begin { base: String, token: String, background: Option<String> },
    Inspect { token: String, pair: Option<[String; 2]> },
    Step { token: String, payload: String },
    Discard { token: String },
    Import { token: String, name: String, transcript: String },
    Export { item: String, token: String },
    Erase { item: String },
    Pronounce { voice: String, text: String, speed: f32, pitch: f32 },
    Prepare { voice: String, text: String },
    Prime { voice: String, text: String },
    Standby {},
}

fn valid_id(id: &str) -> bool {
    id.len() == 32 && id.bytes().all(|b| b.is_ascii_digit() || (b'a'..=b'f').contains(&b))
}

fn profiles(root: &Path) -> Vec<Value> {
    let mut users = Vec::new();
    if let Ok(entries) = fs::read_dir(root) {
        for e in entries.flatten() {
            let Ok(id) = e.file_name().into_string() else { continue };
            if valid_id(&id) && e.file_type().is_ok_and(|t| t.is_dir()) {
                if let Ok(p) = Profile::read(&e.path()) {
                    users.push(json!({"id":id, "name":p.name, "base":p.base,
                        "bytes":catalog::size(&e.path().join("data"))}));
                }
            }
        }
    }
    users.sort_by(|a,b| a["name"].as_str().cmp(&b["name"].as_str()));
    users
}

fn library(root: &Path) -> Value {
    let bases: Vec<Value> = BASES.iter().map(|(id, base)| json!({
        "id":id, "bytes":base.bytes(), "storage":base.storage(), "ready":base.ready(&root.join(id)),
        "source":base.single_source()
    })).collect();
    let active = INSTALLING.lock().ok().and_then(|g|g.clone());
    json!({"state":"available","bases":bases,"users":profiles(root),"installing":active,
           "transfer":download::progress(),
           "speakers":if BASES["kokoro"].ready(&root.join("kokoro")) { &SPEAKERS[..] } else { &[] },
           "downloaded":DOWNLOADED.load(Ordering::Relaxed)})
}

fn stage(root: &Path, operation: impl FnOnce(&Path) -> Result<Value>) -> Result<Value> {
    let _guard = WRITER.try_lock().map_err(|_|anyhow::anyhow!("busy"))?;
    fs::create_dir_all(root)?;
    let path = root.join(".stage");
    if path.exists() { fs::remove_dir_all(&path)?; }
    let result = operation(&path);
    if path.exists() { let _ = fs::remove_dir_all(&path); }
    result
}

fn release() {
    #[cfg(cmb_tts)]
    engine::release();
}

fn execute(command: Request, directory: &Path) -> Result<Value> {
    let root = directory.join("readers");
    let input = |token: &str| -> Result<_> {
        ensure!(valid_id(token));
        let path = directory.join(format!("inbox-{token}"));
        ensure!(catalog::size(&path).is_some_and(|n| n <= 180*1024*1024));
        Ok(path)
    };
    match command {
        Request::Library {} => Ok(library(&root)),
        Request::Progress {} => Ok(download::progress()),
        Request::Begin {base, token, background} => match background {
            Some(options) => download::run(directory, token, base, &options),
            None => transfer::begin(directory, token, base, false),
        },
        Request::Step { token, payload } => transfer::step(directory, token, &payload),
        Request::Discard { token } => {
            download::cancel(&token);
            transfer::discard(&token)
        }
        Request::Inspect { token, pair } => transfer::inspect(directory, token.clone(), &input(&token)?, pair),
        Request::Import { token, name, transcript } => {
            let file = input(&token)?;
            if let Some(base) = transfer::identify(catalog::size(&file).unwrap_or_default()) {
                return execute(Request::Acquire {base, token:Some(token)},directory);
            }
            let result = stage(&root, |tmp| {
                let p = Profile::new(&file, name, transcript, tmp)?;
                let users = profiles(&root);
                for user in &users {
                    let id = user["id"].as_str().unwrap();
                    let current = Profile::read(&root.join(id))?;
                    if current.sha256 == p.sha256 && current.words == p.words {
                        return Ok(json!({"state":"available","user":id,"base":p.base,"existing":true}));
                    }
                    ensure!(current.name != p.name, "duplicate");
                }
                ensure!(users.len() < 128, "full");
                let id = uuid::Uuid::new_v4().simple().to_string();
                fs::rename(tmp, root.join(&id))?;
                Ok(json!({"state":"available","user":id,"base":p.base}))
            });
            let _ = fs::remove_file(file);
            result
        }
        Request::Acquire { base, token } => {
            let meta = BASES.get(&base).ok_or_else(||anyhow::anyhow!("base"))?;
            let file = token.as_deref().map(input).transpose()?;
            let result = stage(&root, |tmp| {
                DOWNLOADED.store(0, Ordering::Relaxed);
                *INSTALLING.lock().unwrap() = Some(base.clone());
                let dest = root.join(&base);
                let result = meta.install(&dest,tmp,file.as_deref());
                *INSTALLING.lock().unwrap() = None;
                DOWNLOADED.store(0, Ordering::Relaxed);
                result?;
                let mut result = library(&root);
                result["installed"] = json!(base);
                Ok(result)
            });
            if let Some(file) = file { let _ = fs::remove_file(file); }
            result
        }
        Request::Export { item, token } => {
            ensure!(valid_id(&item) && valid_id(&token));
            let dir = root.join(item);
            Profile::read(&dir)?.export(&dir, &directory.join(format!("outbox-{token}")))?;
            Ok(json!({"state":"exported"}))
        }
        Request::Erase { item } => {
            ensure!(valid_id(&item) || BASES.contains_key(&item));
            stage(&root, |_| {
                release();
                let dest = root.join(item);
                if dest.exists() { fs::remove_dir_all(dest)?; }
                Ok(library(&root))
            })
        }
        Request::Standby {} => {
            #[cfg(cmb_tts)]
            engine::standby();
            Ok(json!({"state":"idle"}))
        }
        // Only the binary player interface can request audio.
        Request::Pronounce { .. } => anyhow::bail!("unavailable"),
        #[cfg(cmb_tts)]
        Request::Prime {voice,text} => {
            engine::prime(&root, &voice, &text)?;
            Ok(json!({"state":"prepared"}))
        }
        #[cfg(cmb_tts)]
        Request::Prepare {voice,text} => {
            engine::prepare(&root, &voice, &text)?;
            Ok(json!({"state":"prepared"}))
        }
        #[cfg(not(cmb_tts))]
        Request::Prepare { .. } | Request::Prime { .. } => anyhow::bail!("unavailable"),
    }
}

fn worker<T: Send>(run: impl FnOnce() -> Result<T> + Send) -> Result<T> {
    std::thread::scope(|scope| {
        std::thread::Builder::new().stack_size(8*1024*1024)
            .spawn_scoped(scope, run)?.join().map_err(|_|anyhow::anyhow!("worker"))?
    })
}

#[cfg(cmb_tts)]
pub(super) fn audio(command: Request, directory: &Path) -> Result<Vec<u8>> {
    let Request::Pronounce {voice,text,speed,pitch} = command else { anyhow::bail!("audio") };
    worker(|| engine::render(&directory.join("readers"), &voice, &text, speed, pitch))
}

pub(super) fn call(command: Request, directory: &Path) -> Value {
    if !cfg!(cmb_tts) { return json!({"state":"unavailable"}); }
    if matches!(command,Request::Library {}) { return library(&directory.join("readers")); }
    if matches!(command,Request::Progress {}) { return download::progress(); }
    let result = worker(|| execute(command, directory));
    result.unwrap_or_else(|e| {
        let state = e.to_string();
        match state.as_str() {
            "wave"|"words"|"pair"|"full"|"name"|"busy"|"duplicate"|"model"|"mismatch"|"expired"|
            "auth"|"catalog"|"missing"|"limited"|"interrupted"|"cancelled" => json!({"state":state}),
            _ => json!({"state":"error"}),
        }
    })
}

#[cfg(test)]
mod tests;
