//! Select one reference from a local collection without unpacking the project.
//! Keep only the open archive and its index while the user chooses a voice.
use super::profile::{MAX, read_zip, text};
use anyhow::{Result, ensure};
use serde_json::Value;
use sha2::{Digest, Sha256};
use std::{fs::File, io::{Read, Seek, SeekFrom}, path::Path};
use zip::ZipArchive;

pub(super) struct Collection {
    archive: ZipArchive<File>,
    entries: Vec<Entry>,
}

struct Entry {
    label: String,
    audio: String,
    transcript: Option<String>,
    digest: String,
}

fn safe(path: &str) -> bool {
    path.len() <= 512 && !path.contains(['\\', ':', '\0'])
        && path.split('/').all(|part| !matches!(part, "." | ".." | ""))
}

fn label(s: &str) -> String {
    s.split_whitespace().collect::<Vec<_>>().join(" ").chars().take(48).collect()
}

fn text_file(path: &str) -> String {
    format!("{}.txt", &path[..path.len()-4])
}

fn json(zip: &mut ZipArchive<File>, name: &str) -> Result<Value> {
    Ok(serde_json::from_slice(&read_zip(zip, name, 512 * 1024)?)?)
}

impl Collection {
    pub(super) fn inspect(path: &Path) -> Result<Option<Self>> {
        let mut file = File::open(path)?;
        let mut header = [0; 4];
        if file.read_exact(&mut header).is_err() || header != *b"PK\x03\x04" { return Ok(None); }
        // Small portable packs and Torch ZIP64 files use the stricter profile
        // decoder. Only open a larger directory with verified, bounded sizes.
        let size = file.metadata()?.len();
        // A ZIP comment (for example, a Git revision) follows the end record.
        let mut tail = vec![0; (size as usize).min(u16::MAX as usize + 22)];
        file.seek(SeekFrom::End(-(tail.len() as i64)))?;
        file.read_exact(&mut tail)?;
        let Some(pos) = tail.windows(22).rposition(|w| &w[..8] == b"PK\x05\x06\0\0\0\0")
            else { return Ok(None); };
        let end = &tail[pos..];
        let u16_at = |i: usize| u16::from_le_bytes([end[i], end[i+1]]) as usize;
        let u32_at = |i: usize| u32::from_le_bytes(end[i..i+4].try_into().unwrap()) as u64;
        if u32_at(16) + u32_at(12) + end.len() as u64 != size { return Ok(None); }
        let count = u16_at(10);
        ensure!(u16_at(20) == end.len()-22 && u16_at(8) == count &&
            (1..=4096).contains(&count) && u32_at(12) <= 1024 * 1024, "mismatch");
        let mut archive = ZipArchive::new(file)?;
        ensure!(archive.len() == count && !archive.has_duplicate_names() && !archive.has_overlapping_entries()?);
        if archive.index_for_name("voice.json").is_some() { return Ok(None); }
        let names = archive.file_names().flatten().filter(|p| safe(p)).map(|p| p.into_owned()).collect::<Vec<_>>();
        let mut result = Self { archive, entries: Vec::new() };
        if let Some(recipe) = names.iter().find(|p| p.rsplit('/').next() == Some("recipes.json")) {
            result.recipes(recipe)?;
        }
        for audio in names {
            if result.entries.len() >= 128 { break; }
            if !audio.to_ascii_lowercase().ends_with(".wav")
                || result.archive.index_for_name(&text_file(&audio)).is_none()
                || result.entries.iter().any(|e| e.audio == audio) { continue; }
            let name = label(audio[..audio.len()-4].rsplit('/').next().unwrap());
            if text(&name,48) {
                result.entries.push(Entry { label:name, audio, transcript:None, digest:String::new() });
            }
        }
        Ok((!result.entries.is_empty()).then_some(result))
    }

    fn recipes(&mut self, path: &str) -> Result<()> {
        let config = json(&mut self.archive, path)?;
        let Some(roles) = config["recipes"].as_object() else { return Ok(()); };
        let folder = path.strip_suffix("recipes.json").unwrap();
        let names = format!("{folder}characters.json");
        let labels = if self.archive.index_for_name(&names).is_some() {
            json(&mut self.archive, &names)?
        } else { Value::Null };
        for (role, styles) in roles {
            let Some(styles) = styles.as_object() else { continue; };
            let meta = &labels[role];
            let group = meta["display_name"].as_str().or_else(|| meta["name"].as_str()).unwrap_or(role);
            for (mood, entry) in styles {
                if self.entries.len() >= 128 { return Ok(()); }
                let (Some(audio),Some(words)) = (entry["ref_audio"].as_str(),entry["ref_text"].as_str()) else { continue; };
                if !safe(audio) || !audio.to_ascii_lowercase().ends_with(".wav") || !text(words,180) { continue; }
                let Some(file) = Path::new(folder).ancestors().find_map(|p| {
                    let key = p.join(audio).to_str()?.to_owned();
                    self.archive.index_for_name(&key).map(|_| key)
                }) else { continue; };
                if self.entries.iter().any(|e| e.audio == file && e.transcript.as_deref() == Some(words)) { continue; }
                let style = entry["label"].as_str().unwrap_or(mood);
                let name = label(&format!("{group} · {style}"));
                if !text(&name,48) { continue; }
                let digest = entry["ref_sha256"].as_str().unwrap_or_default().into();
                self.entries.push(Entry { label:name, audio:file, transcript:Some(words.into()), digest });
            }
        }
        Ok(())
    }

    pub(super) fn labels(&self) -> Vec<&str> {
        self.entries.iter().map(|entry| entry.label.as_str()).collect()
    }

    pub(super) fn select(&mut self, index: usize) -> Result<(Vec<u8>, String, String)> {
        ensure!(index < self.entries.len());
        let entry = self.entries.swap_remove(index);
        let data = read_zip(&mut self.archive,&entry.audio,MAX)?;
        ensure!(data.starts_with(b"RIFF") && (entry.digest.is_empty()
            || entry.digest == format!("{:x}",Sha256::digest(&data))), "mismatch");
        let words = match entry.transcript {
            Some(text) => text,
            None => String::from_utf8(read_zip(&mut self.archive,&text_file(&entry.audio),4096)?)?
                .trim_start_matches('\u{feff}').trim().to_owned(),
        };
        Ok((data,entry.label,words))
    }
}
