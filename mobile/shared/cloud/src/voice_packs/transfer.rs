//! Single, native-owned import or download. A page can answer a pending request
//! but cannot choose an inbox, file, destination, or URL. Never buffer a model
//! in the WebView or expose a recording to it.
use super::{BASES, Request, catalog, collection::Collection, execute, profile, valid_id};
use anyhow::{Result, bail, ensure};
use base64::{Engine, engine::general_purpose::STANDARD};
use serde::Deserialize;
use zeroize::Zeroizing;
use serde_json::{Value, json};
use std::{
    fs::{self, File}, io::Write, path::{Path, PathBuf}, sync::Mutex, time::{Duration, Instant},
};

pub(super) const BLOCK: usize = 384 * 1024;
const TIMEOUT: Duration = Duration::from_secs(600);
struct Inbox {
    active: Option<Pending>,
    watching: bool,
}
static INBOX: Mutex<Inbox> = Mutex::new(Inbox { active: None, watching: false });

// A single timer covers any number of selections. A lost document cannot
// keep a reference recording or an incomplete file indefinitely.
fn expire() {
    let mut delay = TIMEOUT;
    loop {
        std::thread::sleep(delay);
        let mut inbox = INBOX.lock().unwrap();
        delay = inbox.active.as_ref().map_or(Duration::ZERO,
            |job| TIMEOUT.saturating_sub(job.idle()));
        if delay.is_zero() {
            inbox.active = None;
            inbox.watching = false;
            return;
        }
    }
}

struct Pending {
    token: String,
    root: PathBuf,
    // Only a pending WebView reply can be abandoned. A native worker owns a drop guard.
    touched: Option<Instant>,
    task: Task,
}

enum Task {
    Download { base: String, offset: usize, size: usize, reference: bool },
    Details { wave: bool, input: Zeroizing<Vec<u8>> },
    Collection(Box<Collection>),
}

#[derive(Deserialize)]
#[serde(untagged, deny_unknown_fields)]
enum Reply {
    Chunk { offset: usize, size: usize, data: String },
    Fallback { direct: bool },
    Details { name: String, transcript: String },
    Selection { choice: usize },
}

impl Pending {
    fn idle(&self) -> Duration {
        self.touched.map_or(Duration::ZERO, |time| time.elapsed())
    }
    fn file(&self) -> PathBuf {
        self.root.join(format!("inbox-{}", self.token))
    }

    fn keep(mut self, response: Value) -> Result<Value> {
        let mut inbox = INBOX.lock().unwrap();
        ensure!(inbox.active.as_ref().is_none_or(|p| p.idle() > TIMEOUT), "busy");
        if self.touched.is_some() && !inbox.watching {
            std::thread::Builder::new().name("voice-inbox".into()).spawn(expire)?;
            inbox.watching = true;
        }
        self.touched = self.touched.map(|_| Instant::now());
        inbox.active = Some(self);
        Ok(response)
    }
}

impl Drop for Pending {
    fn drop(&mut self) {
        let _ = fs::remove_file(self.file());
    }
}

pub(super) fn identify(size: usize) -> Option<String> {
    BASES.iter().find(|(_, base)| base.matches_size(size)).map(|(id, _)| id.clone())
}

pub(super) fn begin(root: &Path, token: String, base: String, native: bool) -> Result<Value> {
    let reference = base == "reference";
    ensure!(valid_id(&token) && (BASES.contains_key(&base) || reference));
    fs::create_dir_all(root)?;
    File::create_new(root.join(format!("inbox-{token}")))?;
    // One explicit download authorizes the selected data and, only if
    // missing, its pinned reader. The two transfers share a single inbox.
    let base = if reference && !BASES["zipvoice"].ready(&root.join("readers/zipvoice")) {
        "zipvoice".to_owned()
    } else { base };
    let response = json!({"state":"transfer","base":base,"offset":0});
    let job = Pending {token, root:root.into(), touched:(!native).then(Instant::now),
        task:Task::Download {base,offset:0,size:0,reference}};
    job.keep(response)
}

// Both files must be explicitly selected. Display names are only compared;
// never resolve a sibling path or expose a user's transcript to the document.
fn pair(root: &Path, token: String, first: &Path, names: [String; 2]) -> Result<Value> {
    let other = root.join(format!("inbox-{token}-pair"));
    let files = [first, other.as_path()];
    let parts = names.each_ref().map(|name| name.rsplit_once('.').unwrap_or_default());
    let audio = usize::from(parts[0].1.eq_ignore_ascii_case("txt"));
    let (name, ext) = parts[audio];
    let (stem, txt) = parts[1-audio];
    ensure!(ext.eq_ignore_ascii_case("wav") && txt.eq_ignore_ascii_case("txt") && stem == name
        && profile::text(name,48) && !name.contains(['/', '\\'])
        && catalog::size(files[audio]).is_some_and(|n| n <= profile::MAX)
        && catalog::size(files[1-audio]).is_some_and(|n| n <= 4096), "pair");
    let words = fs::read_to_string(files[1-audio]).map_err(|_| anyhow::anyhow!("words"))?;
    let transcript = words.trim_start_matches('\u{feff}').split_whitespace().collect::<Vec<_>>().join(" ");
    ensure!(profile::text(&transcript,180), "words");
    let mut tag = [0;4];
    std::io::Read::read_exact(&mut File::open(files[audio])?, &mut tag)?;
    ensure!(&tag == b"RIFF", "wave");
    if audio == 1 {
        fs::remove_file(first)?;
        fs::rename(other,first)?;
    }
    execute(Request::Import {token, name:name.into(), transcript}, root)
}

pub(super) fn inspect(root: &Path, token: String, file: &Path, names: Option<[String; 2]>) -> Result<Value> {
    if let Some(names) = names {
        return pair(root,token,file,names);
    }
    let size = catalog::size(file).unwrap_or_default();
    if let Some(base) = identify(size) {
        return execute(Request::Acquire {base,token:Some(token)}, root);
    }
    if let Some(collection) = Collection::inspect(file)? {
        let response = json!({"state":"details","options":collection.labels()});
        fs::remove_file(file)?;
        return Pending {token, root:root.into(), touched:Some(Instant::now()),
            task:Task::Collection(Box::new(collection))}.keep(response);
    }
    ensure!(size <= profile::MAX, "mismatch");
    // A portable file includes its own name and transcript. For a raw tensor
    // or recording, prompt only for missing metadata after validating the data.
    let input = Zeroizing::new(fs::read(file)?);
    let result = execute(Request::Import {token:token.clone(),name:String::new(),transcript:String::new()},root);
    let wave = result.as_ref().is_err_and(|e| e.to_string() == "words");
    if !wave && !result.as_ref().is_err_and(|e| e.to_string() == "name") {
        return result;
    }
    let response = json!({"state":"details","wave":wave});
    Pending {token, root:root.into(), touched:Some(Instant::now()), task:Task::Details {wave,input}}.keep(response)
}

pub(super) fn discard(token: &str) -> Result<Value> {
    let mut inbox = INBOX.lock().unwrap();
    if inbox.active.as_ref().is_some_and(|p| p.token == token) { inbox.active = None; }
    Ok(json!({"state":"cancelled"}))
}

fn installed(mut job: Pending, value: Value) -> Result<Value> {
    if matches!(job.task, Task::Download {reference:true, ..}) {
        File::create_new(job.file())?;
        job.task = Task::Download {base:"reference".into(),offset:0,size:0,reference:false};
        return job.keep(json!({"state":"transfer","base":"reference","offset":0}));
    }
    Ok(value)
}

pub(super) fn step(root: &Path, token: String, payload: &str) -> Result<Value> {
    let reply = serde_json::from_str(payload);
    apply(root, token, reply)
}

pub(super) fn chunk(root: &Path, token: &str, offset: usize, size: usize, data: String) -> Result<Value> {
    apply(root, token.into(), Ok(Reply::Chunk {offset, size, data}))
}

fn apply(root: &Path, token: String, reply: serde_json::Result<Reply>) -> Result<Value> {
    let mut job = {
        let mut inbox = INBOX.lock().unwrap();
        ensure!(inbox.active.as_ref().is_some_and(|p| p.token == token && p.root == root), "expired");
        inbox.active.take().unwrap()
    };
    ensure!(job.idle() <= TIMEOUT, "expired");
    let file = job.file();
    match (&mut job.task, reply?) {
        (Task::Collection(collection), Reply::Selection {choice}) => {
            let (data,name,transcript) = collection.select(choice)?;
            File::create_new(file)?.write_all(&data)?;
            execute(Request::Import {token,name,transcript}, root)
        }
        (Task::Details {wave,input}, Reply::Details {name, transcript}) => {
            ensure!(name.len() <= 192 && transcript.len() <= 720 && (*wave || transcript.is_empty()));
            File::create_new(file)?.write_all(input)?;
            execute(Request::Import {token,name,transcript}, root)
        }
        (Task::Download {base,..}, Reply::Fallback {direct:true}) => {
            let _ = fs::remove_file(file);
            let result = execute(Request::Acquire {base:base.clone(), token:None},root)?;
            installed(job, result)
        }
        (Task::Download {base,offset,size,..}, Reply::Chunk {offset:start,size:total,data}) => {
            ensure!(start == *offset && start < total && data.len() <= BLOCK * 4 / 3);
            if start == 0 {
                if base == "reference" { ensure!(total <= profile::MAX); }
                else { ensure!(identify(total).as_deref() == Some(base.as_str())); }
                *size = total;
            }
            ensure!(*size == total && catalog::size(&file) == Some(start));
            let block = STANDARD.decode(data)?;
            ensure!(block.len() == (total - start).min(BLOCK));
            fs::OpenOptions::new().append(true).open(&file)?.write_all(&block)?;
            *offset += block.len();
            if *offset < total {
                let next = *offset;
                job.keep(json!({"state":"transfer","offset":next}))
            } else {
                if base == "reference" {
                    // A public source may provide only a portable WAV plus words,
                    // never an executable graph or an arbitrary native command.
                    let raw = fs::read(&file)?;
                    profile::validate_reference(&raw)?;
                    return execute(Request::Import {token,name:String::new(),transcript:String::new()},root);
                }
                let result = execute(Request::Acquire {base:base.clone(),token:Some(token)},root)?;
                installed(job, result)
            }
        }
        _ => bail!("mismatch"),
    }
}
