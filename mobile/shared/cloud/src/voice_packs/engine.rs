//! A single warm CPU reader, shared between previews and conversation turns.
//! Only native players receive the generated WAV. Never send it to the page.
use super::{catalog::BASES, profile::{self, Profile, Reference}, prompt, spoken::Lexicon, valid_id};
use anyhow::{Result, bail, ensure};
use sha2::{Digest, Sha256};
use zeroize::Zeroizing;
use std::{
    collections::VecDeque,
    ffi::{CString, c_char, c_void},
    fs, io::Write,
    path::{Path, PathBuf},
    sync::{Arc, Mutex, atomic::{AtomicUsize, Ordering}},
    time::{Duration, Instant},
};

unsafe extern "C" {
    fn cmb_reader_create(kind: i32, model: *const c_char, tokens: *const c_char, lexicon: *const c_char,
        voices: *const c_char, rules: *const c_char, decoder: *const c_char, vocoder: *const c_char) -> *mut c_void;
    fn cmb_reader_phrase(reader: *mut c_void, text: *const c_char, speaker: i32, reference: *const f32,
        length: i32, rate: i32, phones: *const *const c_char, counts: *const i32, steps: i32,
        samples: *mut i16, capacity: i32, sample_rate: *mut i32) -> i32;
    fn cmb_reader_destroy(reader: *mut c_void);
}

struct Prepared {
    digest: [u8; 32],
    rate: u32,
    samples: Zeroizing<Vec<i16>>,
}

struct Voice {
    clip: Reference,
    phones: Vec<CString>,
    prefix: Option<prompt::Prefix>,
}

impl Voice {
    fn open(words: &Lexicon, bytes: &[u8], caption: &str) -> Result<Self> {
        let phones = words.phones(caption, usize::MAX)?.pop().unwrap_or_default();
        ensure!(!phones.is_empty());
        let mut clip = profile::wave(bytes)?;
        let prefix = prompt::prepare(&mut clip.samples, clip.rate as usize, &phones);
        Ok(Self { clip, phones, prefix })
    }

    fn render(&self, handle: *mut c_void, words: &Lexicon, text: &str, samples: &mut [i16], rate: &mut i32) -> Result<usize> {
        let mut phrase = text.to_owned();
        if phrase.ends_with(char::is_alphanumeric) { phrase.push('。'); }
        let short = self.prefix.as_ref().filter(|p| prompt::can_shorten(text, p.samples, self.clip.samples.len()));
        let steps = prompt::steps(text);
        let count = short.map_or(self.clip.samples.len(), |p| p.samples);
        let prompt = short.map_or(&self.phones, |p| &p.phones);
        // The decoder estimates output frames from the reference cadence.
        // Split a slow voice earlier, before allocating the model's tensors.
        let limit = (prompt.len() * self.clip.rate as usize * 6 / count).min(72);
        ensure!(limit > 0);
        let mut len = 0;
        for part in words.phones(&phrase, limit)? {
            let phones: Vec<_> = prompt.iter().chain(&part).map(|p| p.as_ptr()).collect();
            let counts = [prompt.len() as i32, part.len() as i32];
            let out = &mut samples[len..];
            let n = unsafe {
                cmb_reader_phrase(handle, c"tokens".as_ptr(), 0, self.clip.samples.as_ptr(),
                    count as i32, self.clip.rate, phones.as_ptr(), counts.as_ptr(), steps,
                    out.as_mut_ptr(), out.len() as i32, rate)
            };
            ensure!(n > 0);
            len += n as usize;
        }
        Ok(len)
    }
}

struct Reader {
    handle: *mut c_void,
    key: PathBuf,
    reference: Option<(Lexicon, Voice)>,
    last_use: Instant,
    last_playback: Option<Instant>,
}

// All use and destruction are serialized by CACHE. No pointers escape a call.
unsafe impl Send for Reader {}
impl Drop for Reader {
    fn drop(&mut self) {
        if let Ok(mut ready) = READY.lock() { ready.clear(); }
        unsafe { cmb_reader_destroy(self.handle) };
    }
}

static CACHE: Mutex<Option<Reader>> = Mutex::new(None);
// Never hold READY while taking CACHE. Playback can take an immutable
// phrase while the single model is busy generating a later one.
static READY: Mutex<VecDeque<Arc<Prepared>>> = Mutex::new(VecDeque::new());
static EPOCH: AtomicUsize = AtomicUsize::new(0);
const TTL: Duration = Duration::from_secs(40);
// Only an actual reference-voice playback earns extra time for the graph.
// Discard phrase audio at its original deadline, even between articles.
const MODEL_TTL: Duration = Duration::from_secs(90);
// At most 4 MiB of PCM per warm reader. Retain neither text nor audio on disk.
const SAMPLE_BUDGET: usize = 4 * 1024 * 1024 / size_of::<i16>();

fn prepared(digest: &[u8; 32]) -> Option<Arc<Prepared>> {
    let mut ready = READY.lock().ok()?;
    let index = ready.iter().position(|p| &p.digest == digest)?;
    let hit = ready.remove(index)?;
    ready.push_front(hit.clone());
    Some(hit)
}

pub(super) fn release() {
    EPOCH.fetch_add(1, Ordering::SeqCst);
    standby();
}

// Memory pressure may arrive while audio is being rendered. Let the active
// call finish instead of invalidating the user's in-flight request.
pub(super) fn standby() {
    if let Ok(mut slot) = CACHE.lock() { *slot = None; }
}

fn next_expiry(idle: Duration, since_playback: Option<Duration>) -> Duration {
    if idle < TTL { return TTL - idle; }
    // New audio may arrive during this wait. Do not sleep past its deadline.
    since_playback.map_or(Duration::ZERO, |age| MODEL_TTL.saturating_sub(age).min(TTL))
}

fn expire() {
    loop {
        let wait = {
            let Ok(mut slot) = CACHE.lock() else { return };
            let Some(reader) = slot.as_ref() else { return };
            let idle = reader.last_use.elapsed();
            let left = next_expiry(idle, reader.last_playback.map(|at| at.elapsed()));
            if left.is_zero() {
                *slot = None;
                return;
            }
            if idle >= TTL && let Ok(mut ready) = READY.lock() { ready.clear(); }
            left
        };
        std::thread::sleep(wait);
    }
}

struct TemporaryFile(PathBuf);
impl Drop for TemporaryFile {
    fn drop(&mut self) { let _ = fs::remove_file(&self.0); }
}

impl Reader {
    fn played(&mut self) {
        self.last_use = Instant::now();
        self.last_playback = self.reference.is_some().then_some(self.last_use);
    }

    fn open(root: &Path, key: PathBuf, base: &str, profile: Option<Profile>) -> Result<Self> {
        let dir = root.join(base);
        BASES[base].verify(&dir)?;
        let mut speaker = dir.join("voices.bin");
        let mut reference = None;
        let mut temporary = None;
        if let Some(p) = profile {
            let bytes = p.verify(&key)?;
            if base == "kokoro" {
                profile::vector(&bytes)?;
                // Kokoro reads exactly n_speakers × style_dim floats and calls
                // exit() on a size mismatch. Use a sparse, transient 103-row
                // bank with only slot zero populated. Persist one vector only.
                speaker = key.join(".slots");
                if speaker.exists() { fs::remove_file(&speaker)?; }
                let mut bank = fs::File::create_new(&speaker)?;
                temporary = Some(TemporaryFile(speaker.clone()));
                bank.set_len(fs::metadata(dir.join("voices.bin"))?.len())?;
                bank.write_all(&bytes)?;
                bank.flush()?;
                ensure!(bank.metadata()?.len() == super::SPEAKERS.len() as u64 * bytes.len() as u64);
            } else {
                reference = Some((bytes, p.words));
            }
        }
        let (kind, model, dictionaries, rules) = match base {
            "chaowen" => (1,"zh_CN-chaowen-medium.onnx","lexicon.txt","phone.fst,date.fst,number.fst"),
            "kokoro" => (2,"model.int8.onnx","lexicon-us-en.txt,lexicon-zh.txt","phone-zh.fst,date-zh.fst,number-zh.fst"),
            "zipvoice" if reference.is_some() => (3,"encoder.int8.onnx","",""),
            _ => bail!("base"),
        };
        let path = |names: &str| -> Result<CString> {
            let names = names.split(',').filter(|s| !s.is_empty()).map(|n|
                dir.join(n).to_string_lossy().into_owned()).collect::<Vec<_>>();
            Ok(CString::new(names.join(","))?)
        };
        // Only verified assets reach either worker. Build the dictionary while
        // the runtime optimizes the graph, once per base rather than per style.
        std::thread::scope(|scope| {
            let dictionary = if let Some((bytes, caption)) = reference {
                let dir = &dir;
                Some(std::thread::Builder::new().spawn_scoped(scope, move || -> Result<_> {
                    let words = Lexicon::open(dir)?;
                    let voice = Voice::open(&words, &bytes, &caption)?;
                    Ok((words, voice))
                })?)
            } else { None };
            let handle = unsafe {
                cmb_reader_create(kind, path(model)?.as_ptr(), path("tokens.txt")?.as_ptr(),
                    path(dictionaries)?.as_ptr(), CString::new(speaker.as_os_str().as_encoded_bytes())?.as_ptr(),
                    path(rules)?.as_ptr(), path("decoder.int8.onnx")?.as_ptr(), path("vocos_24khz.onnx")?.as_ptr())
            };
            drop(temporary);
            ensure!(!handle.is_null());
            let mut reader = Self { handle, key, reference: None, last_use: Instant::now(), last_playback: None };
            if let Some(task) = dictionary {
                reader.reference = Some(task.join().map_err(|_| anyhow::anyhow!("dictionary"))??);
            }
            Ok(reader)
        })
    }

    fn phrase(&mut self, digest: [u8; 32], speaker: i32, text: &str) -> Result<Arc<Prepared>> {
        if let Some(hit) = prepared(&digest) {
            self.last_use = Instant::now();
            return Ok(hit);
        }
        let mut samples = vec![0i16; 24000*36];
        let mut rate = 0;
        let len = if let Some((words, voice)) = &self.reference {
            voice.render(self.handle, words, text, &mut samples, &mut rate)?
        } else {
            unsafe {
                cmb_reader_phrase(self.handle, CString::new(text)?.as_ptr(), speaker, std::ptr::null(), 0, 0,
                    std::ptr::null(), std::ptr::null(), 0, samples.as_mut_ptr(), samples.len() as i32, &mut rate) as usize
            }
        };
        self.last_use = Instant::now();
        ensure!(len > 0 && (16000..=48000).contains(&rate));
        samples.truncate(len);
        ensure!(samples.iter().any(|x| x.unsigned_abs() > 4));
        if self.reference.is_some() {
            super::spoken::finish_clause(&mut samples, rate as usize, text);
        }
        samples.shrink_to_fit();
        let mut ready = READY.lock().map_err(|_| anyhow::anyhow!("engine"))?;
        let mut used = ready.iter().map(|p| p.samples.len()).sum::<usize>() + samples.len();
        while used > SAMPLE_BUDGET {
            let Some(old) = ready.pop_back() else { break };
            used -= old.samples.len();
        }
        let audio = Arc::new(Prepared { digest, rate: rate as u32, samples: Zeroizing::new(samples) });
        ready.push_front(audio.clone());
        Ok(audio)
    }
}

fn phrase_id(root: &Path, id: &str, text: &str) -> Result<[u8;32]> {
    ensure!(text.chars().count() <= 140 && text.chars().any(char::is_alphanumeric) && !text.chars().any(char::is_control));
    Ok(Sha256::new().chain_update(root.as_os_str().as_encoded_bytes()).chain_update([0])
        .chain_update(id).chain_update([0]).chain_update(text).finalize().into())
}

fn resolve(root: &Path, id: &str) -> Result<(PathBuf, String, i32, Option<Profile>)> {
    let (key, base, sid, profile) = if let Some(key) = id.strip_prefix("pack:user:") {
        ensure!(valid_id(key));
        let dir = root.join(key);
        let p = Profile::read(&dir)?;
        (dir, p.base.clone(), 0, Some(p))
    } else if let Some(num) = id.strip_prefix("pack:kokoro:") {
        let n: i32 = num.parse()?;
        ensure!((0..super::SPEAKERS.len() as i32).contains(&n));
        (root.join("kokoro"), "kokoro".into(), n, None)
    } else {
        ensure!(id == "pack:chaowen");
        (root.join("chaowen"), "chaowen".into(), 0, None)
    };
    Ok((key,base,sid,profile))
}

// Prepare one phrase per call. Do not load or switch models
// in the background. Only matching text and speaker can consume this audio.
pub(super) fn prepare(root: &Path, id: &str, text: &str) -> Result<()> {
    let epoch = EPOCH.load(Ordering::SeqCst);
    let digest = phrase_id(root, id, text)?;
    if prepared(&digest).is_some() { return Ok(()); }
    // The previous player may still be finishing this phrase. Recheck
    // the queue under the model lock, unless playback has already moved on.
    let mut cache = CACHE.lock().map_err(|_| anyhow::anyhow!("engine"))?;
    ensure!(epoch == EPOCH.load(Ordering::SeqCst));
    let reader=cache.as_mut().ok_or_else(||anyhow::anyhow!("idle"))?;
    let (key,_,sid,_)=resolve(root,id)?;
    ensure!(reader.key==key);
    reader.phrase(digest, sid, text)?;
    Ok(())
}

fn load(cache: &mut Option<Reader>, root: &Path, id: &str) -> Result<i32> {
    let (key,base,sid,profile)=resolve(root,id)?;
    // A reference recording conditions one inference. Unlike a Kokoro
    // speaker bank it is not part of the graph. Keep the old voice on error.
    if let Some(reader) = cache.as_mut()
        && reader.key != key && reader.key.parent() == Some(root) && base == "zipvoice"
        && let (Some((words, voice)), Some(p)) = (&mut reader.reference, &profile)
    {
        *voice = Voice::open(words, &p.verify(&key)?, &p.words)?;
        reader.key = key;
        reader.last_playback = None;
        READY.lock().map_err(|_| anyhow::anyhow!("engine"))?.clear();
        reader.last_use = Instant::now();
        return Ok(sid);
    }
    if cache.as_ref().is_none_or(|c| c.key != key) {
        let empty = cache.is_none();
        *cache = None;
        let reader = Reader::open(root, key, &base, profile)?;
        if empty {
            std::thread::Builder::new().stack_size(512*1024).spawn(expire)?;
        }
        *cache = Some(reader);
    }
    Ok(sid)
}

// An empty request prepares the model without reading any conversation.
// Never queue behind playback or displace a different warm reader.
pub(super) fn prime(root: &Path, id: &str, text: &str) -> Result<()> {
    let key = id.strip_prefix("pack:user:").filter(|key| valid_id(key))
        .ok_or_else(|| anyhow::anyhow!("voice"))?;
    let digest = (!text.is_empty()).then(|| phrase_id(root, id, text)).transpose()?;
    let mut cache = CACHE.try_lock().map_err(|_| anyhow::anyhow!("busy"))?;
    ensure!(cache.as_ref().is_none_or(|reader| reader.key == root.join(key)));
    let sid = load(&mut cache, root, id)?;
    if let Some(digest) = digest { cache.as_mut().unwrap().phrase(digest, sid, text)?; }
    Ok(())
}

pub(super) fn render(root: &Path, id: &str, text: &str, speed: f32, pitch: f32) -> Result<Vec<u8>> {
    ensure!((0.75..=2.0).contains(&speed) && (0.7..=1.4).contains(&pitch));
    let digest=phrase_id(root,id,text)?;
    let epoch = EPOCH.fetch_add(1, Ordering::SeqCst).wrapping_add(1);
    let phrase = if let Some(hit) = prepared(&digest) {
        if let Ok(mut cache) = CACHE.try_lock() && let Some(reader) = cache.as_mut() {
            reader.played();
        }
        hit
    } else {
        let mut cache = CACHE.lock().map_err(|_| anyhow::anyhow!("engine"))?;
        ensure!(epoch == EPOCH.load(Ordering::SeqCst));
        let sid = load(&mut cache, root, id)?;
        let reader = cache.as_mut().unwrap();
        let phrase = reader.phrase(digest, sid, text)?;
        reader.played();
        phrase
    };
    ensure!(epoch == EPOCH.load(Ordering::SeqCst));
    super::tempo::wave(&phrase.samples, phrase.rate, speed, pitch)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_played_reference_models_outlast_the_audio_cache() {
        assert_eq!(next_expiry(TTL, None), Duration::ZERO);
        assert_eq!(next_expiry(TTL, Some(TTL)), TTL.min(MODEL_TTL - TTL));
        let minute = Duration::from_secs(60);
        assert_eq!(next_expiry(minute, Some(minute)), MODEL_TTL - minute);
        assert_eq!(next_expiry(MODEL_TTL, Some(MODEL_TTL)), Duration::ZERO);
        assert_eq!(next_expiry(Duration::ZERO, Some(minute)), TTL);
    }

    #[test]
    fn playback_can_read_its_own_pcm_while_the_model_is_busy() -> Result<()> {
        let _guard = super::super::tests::TRANSFER_TEST.lock().unwrap();
        let root = Path::new("reader");
        let id = "pack:user:00000000000000000000000000000000";
        let digest = phrase_id(root, id, "下一句")?;
        for (dir, voice, text) in [(Path::new("other"),id,"下一句"), (root,"pack:chaowen","下一句"),
                (root,id,"上一句")] {
            assert_ne!(digest, phrase_id(dir,voice,text)?);
        }
        let busy = CACHE.lock().unwrap();
        READY.lock().unwrap().push_front(Arc::new(Prepared {
            digest, rate: 24000, samples: Zeroizing::new(vec![700; 2400]),
        }));
        let (send, receive) = std::sync::mpsc::channel();
        let task = std::thread::spawn(move || send.send(render(root, id, "下一句", 1., 1.)));
        let wave = receive.recv_timeout(Duration::from_secs(2));
        drop(busy);
        task.join().unwrap().unwrap();
        READY.lock().unwrap().clear();
        assert_eq!(wave??.len(), 44 + 4800);
        Ok(())
    }
}
