//! Data-only imports. No deserialization of Python objects, model graphs,
//! scripts or filesystem paths from a training project.
use super::catalog::size;
use anyhow::{Result, bail, ensure};
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use std::{fs, io::{Cursor, Read}, path::Path};

const VECTOR: usize = 510 * 256 * 4;
pub(super) const MAX: usize = 4 * 1024 * 1024;

#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub(super) struct Profile {
    pub name: String,
    pub base: String,
    pub words: String,
    pub sha256: String,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Manifest {
    format: String,
    name: String,
    file: String,
    #[serde(default)]
    transcript: String,
    sha256: String,
}

pub(super) struct Reference {
    pub rate: i32,
    pub samples: Vec<f32>,
}

fn le16(b: &[u8]) -> u16 { u16::from_le_bytes(b[..2].try_into().unwrap()) }
fn le32(b: &[u8]) -> u32 { u32::from_le_bytes(b[..4].try_into().unwrap()) }

pub(super) fn wave(data: &[u8]) -> Result<Reference> {
    ensure!(data.len() >= 44 && data.starts_with(b"RIFF") && &data[8..12] == b"WAVE"
            && le32(&data[4..]) as usize + 8 == data.len());
    let mut chunks = &data[12..];
    let mut format = None;
    let mut audio = None;
    while chunks.len() >= 8 {
        let len = le32(&chunks[4..]) as usize;
        let body = chunks.get(8..8+len).ok_or_else(|| anyhow::anyhow!("truncated"))?;
        match &chunks[0..4] {
            b"fmt " => {
                ensure!(format.is_none() && body.len() >= 16);
                let channels = le16(&body[2..]) as usize;
                let rate = le32(&body[4..]) as usize;
                ensure!(matches!(channels, 1|2) && (16000..=48000).contains(&rate));
                let bits = le16(&body[14..]);
                let width = (bits / 8) as usize;
                let mut kind = le16(body);
                if kind == 0xfffe {
                    // WAVEFORMATEXTENSIBLE. Only PCM and IEEE floats with the
                    // standard subtype GUID are data, never load a codec.
                    ensure!(body.len() >= 40 && le16(&body[16..]) >= 22 &&
                        (1..=bits).contains(&le16(&body[18..])) &&
                        body[26..40] == [0,0,0,0,16,0,128,0,0,170,0,56,155,113]);
                    kind = le16(&body[24..]);
                }
                ensure!(((kind == 1 && matches!(bits,16|24|32)) || (kind == 3 && bits == 32))
                    && le16(&body[12..]) as usize == channels*width
                    && le32(&body[8..]) as usize == channels*width*rate);
                format = Some((channels, rate, width, kind));
            }
            b"data" => {
                ensure!(audio.is_none());
                audio = Some(body);
            }
            _ => {}
        }
        chunks = chunks.get(8 + len + (len % 2)..).ok_or_else(|| anyhow::anyhow!("padding"))?;
    }
    let (Some((channels, rate, width, kind)), Some(audio)) = (format, audio) else { bail!("wave") };
    let stride = width * channels;
    let count = audio.len() / stride;
    ensure!(chunks.is_empty() && audio.len() == count*stride && (2*rate..=10*rate).contains(&count));
    let mut samples = Vec::with_capacity(count);
    for frame in audio.chunks_exact(stride) {
        let mut total = 0.0;
        for channel in frame.chunks_exact(width) {
            total += if kind == 3 {
                let value = f32::from_le_bytes(channel.try_into()?);
                ensure!(value.is_finite());
                value.clamp(-1.0,1.0)
            } else {
                let mut aligned = [0;4];
                aligned[4-width..].copy_from_slice(channel);
                i32::from_le_bytes(aligned) as f32 / 2147483648.0
            };
        }
        samples.push(total / channels as f32);
    }
    let mean = samples.iter().sum::<f32>() / count as f32;
    ensure!(samples.iter().filter(|&&s| (s-mean).abs() > 0.004 && s.abs() < 0.9999).count() >= rate/8);
    Ok(Reference { rate: rate as i32, samples })
}

pub(super) fn vector(raw: &[u8]) -> Result<()> {
    ensure!(raw.len() == VECTOR);
    let mut sum = 0.0;
    for chunk in raw.chunks_exact(4) {
        let value = f32::from_le_bytes(chunk.try_into()?);
        ensure!(value.is_finite() && value.abs() <= 8.0);
        sum += value * value;
    }
    ensure!(sum > 0.01);
    Ok(())
}

fn tensor(raw: &[u8]) -> Result<&[u8]> {
    if raw.len() == VECTOR { return Ok(raw); }
    ensure!((VECTOR+10..=VECTOR+8192).contains(&raw.len()));
    let offset = u64::from_le_bytes(raw[..8].try_into()?);
    ensure!(offset == (raw.len()-VECTOR-8) as u64);
    let (header, values) = raw.split_at(raw.len()-VECTOR);
    let mut tensors: serde_json::Map<String, serde_json::Value> = serde_json::from_slice(&header[8..])?;
    tensors.remove("__metadata__");
    ensure!(tensors.len() == 1);
    let meta = tensors.values().next().unwrap();
    ensure!(meta["dtype"] == "F32" && meta["data_offsets"] == serde_json::json!([0,VECTOR])
        && (meta["shape"] == serde_json::json!([510,1,256]) || meta["shape"] == serde_json::json!([510,256])));
    Ok(values)
}

pub(super) fn read_zip<R: Read + std::io::Seek>(zip: &mut zip::ZipArchive<R>, name: &str, max: usize) -> Result<Vec<u8>> {
    let entry = zip.by_name(name)?;
    let size = entry.size();
    ensure!(entry.is_file() && size <= max as u64);
    let mut result = Vec::with_capacity(size as usize);
    entry.take(max as u64+1).read_to_end(&mut result)?;
    ensure!(result.len() == size as usize);
    Ok(result)
}

pub(super) fn text(s: &str, limit: usize) -> bool {
    !s.trim().is_empty() && s.chars().count() <= limit && s.chars().all(|c| !c.is_control()
        && !matches!(c, '\u{202a}'..='\u{202e}' | '\u{2066}'..='\u{2069}'))
}

fn archive(raw: &[u8]) -> Result<zip::ZipArchive<Cursor<&[u8]>>> {
    // Both a torch.save tensor and a portable voice have a short, unannotated
    // central directory. Bound its allocation before accepting either.
    ensure!(raw.len() >= 22);
    let end=&raw[raw.len()-22..];
    ensure!(&end[..8] == b"PK\x05\x06\0\0\0\0" && (1..=16).contains(&le16(&end[10..]))
        && le32(&end[12..])<=16384 && le16(&end[20..])==0);
    let count = le16(&end[10..]);
    let offset = le32(&end[16..]) as usize;
    let length = le32(&end[12..]) as usize;
    let index_end = offset + length;
    ensure!(end[8..10] == end[10..12]);
    // torch.save can include a ZIP64 trailer even for a single small tensor.
    // Accept the fixed-size, single-disk form only with matching directory data.
    if index_end != raw.len()-22 {
        ensure!(index_end + 76 == raw.len()-22);
        let ext = &raw[index_end..];
        let field = |i: usize| u64::from_le_bytes(ext[i..i+8].try_into().unwrap());
        ensure!(ext[..4] == *b"PK\x06\x06" && field(4) == 44 && field(16) == 0
            && field(24) == count as u64 && field(32) == count as u64
            && field(40) == length as u64 && field(48) == offset as u64
            && ext[56..64] == *b"PK\x06\x07\0\0\0\0" && field(64) == index_end as u64
            && le32(&ext[72..]) == 1);
    }
    let zip = zip::ZipArchive::new(Cursor::new(raw))?;
    ensure!(zip.len() == count as usize);
    Ok(zip)
}

pub(super) fn validate_reference(raw: &[u8]) -> Result<()> {
    let mut zip = archive(raw)?;
    let meta: Manifest = serde_json::from_slice(&read_zip(&mut zip, "voice.json", 4096)?)?;
    ensure!(zip.len() == 2 && meta.file == "reference.wav" && meta.format == "cmb-voice/1");
    Ok(())
}

fn unpack(raw: &[u8], name: &mut String, words: &mut String) -> Result<Vec<u8>> {
    if !raw.starts_with(b"PK\x03\x04") { return Ok(raw.to_vec()); }
    let mut zip = archive(raw)?;
    if zip.index_for_name("voice.json").is_some() {
        let meta: Manifest = serde_json::from_slice(&read_zip(&mut zip,"voice.json",4096)?)?;
        ensure!(meta.format == "cmb-voice/1" && zip.len() == 2
            && matches!(meta.file.as_str(), "reference.wav"|"voice.bin"|"voice.pt"|"voice.safetensors"));
        let payload = read_zip(&mut zip, &meta.file, MAX)?;
        ensure!(format!("{:x}", Sha256::digest(&payload)) == meta.sha256);
        if name.is_empty() { *name = meta.name; }
        if words.is_empty() { *words = meta.transcript; }
        if meta.file == "voice.pt" { return torch_vector(&mut archive(&payload)?); }
        if meta.file == "reference.wav" { ensure!(payload.starts_with(b"RIFF")); }
        else { ensure!(!payload.starts_with(b"RIFF")); }
        return Ok(payload);
    }
    torch_vector(&mut zip)
}

// torch.save(tensor) keeps the actual contiguous storage separately from the
// pickle. We read only data/0, validate every float and never interpret data.pkl.
fn torch_vector(zip: &mut zip::ZipArchive<Cursor<&[u8]>>) -> Result<Vec<u8>> {
    ensure!((2..=16).contains(&zip.len()));
    let names = (0..zip.len()).map(|i| Ok(zip.by_index(i)?.name()?.into_owned()))
        .collect::<Result<Vec<_>>>()?;
    let prefix = names.iter().find_map(|n| n.strip_suffix("/data/0")).ok_or_else(|| anyhow::anyhow!("tensor"))?;
    ensure!(!prefix.is_empty() && !prefix.contains(['/', '\\']) && !matches!(prefix,"."|".."));
    ensure!(zip.index_for_name(&format!("{prefix}/data.pkl")).is_some()
        && names.iter().filter(|n| n.contains("/data/")).count() == 1);
    let order = format!("{prefix}/byteorder");
    if zip.index_for_name(&order).is_some() {
        ensure!(read_zip(zip, &order, 8)? == b"little");
    }
    let data = read_zip(zip, &format!("{prefix}/data/0"), VECTOR)?;
    ensure!(data.len() == VECTOR);
    Ok(data)
}

impl Profile {
    pub(super) fn new(input: &Path, name: String, transcript: String, stage: &Path) -> Result<Self> {
        ensure!(size(input).is_some_and(|n| n <= MAX));
        let mut name = name.trim().to_owned();
        let mut words = transcript.trim().to_owned();
        let mut payload = unpack(&fs::read(input)?, &mut name, &mut words)?;
        name = name.trim().to_owned();
        let (base, data) = if payload.starts_with(b"RIFF") {
            let clip = wave(&payload).map_err(|_| anyhow::anyhow!("wave"))?;
            // Keep only normalized audio. Never retain BWF or device metadata.
            let pcm = clip.samples.iter().map(|s| (s * 32768.0).floor() as i16).collect::<Vec<_>>();
            payload = super::tempo::wave(&pcm, clip.rate as u32, 1.0, 1.0)?;
            wave(&payload).map_err(|_| anyhow::anyhow!("wave"))?;
            words = words.split_whitespace().collect::<Vec<_>>().join(" ");
            ensure!(text(&words, 180) && words.chars().any(char::is_alphanumeric), "words");
            ("zipvoice", payload.as_slice())
        } else {
            let data = tensor(&payload)?;
            vector(data)?;
            words.clear();
            ("kokoro", data)
        };
        ensure!(text(&name, 48), "name");
        let meta = Self { base: base.into(), name, words, sha256: format!("{:x}", Sha256::digest(data)) };
        fs::create_dir(stage)?;
        fs::write(stage.join("data"), data)?;
        fs::write(stage.join("meta.json"), serde_json::to_vec(&meta)?)?;
        Ok(meta)
    }

    pub(super) fn read(dir: &Path) -> Result<Self> {
        ensure!(size(&dir.join("meta.json")).is_some_and(|n| n < 4096));
        let value: Self = serde_json::from_slice(&fs::read(dir.join("meta.json"))?)?;
        ensure!(text(&value.name,48) && matches!(value.base.as_str(),"kokoro"|"zipvoice")
            && (value.base == "kokoro" || text(&value.words,180) && value.words.chars().any(char::is_alphanumeric))
            && size(&dir.join("data")).is_some_and(|n| n <= MAX));
        Ok(value)
    }

    pub(super) fn export(&self, dir: &Path, output: &Path) -> Result<()> {
        use std::io::Write;
        use zip::{ZipWriter, write::SimpleFileOptions, CompressionMethod};
        let data = self.verify(dir)?;
        let file = if self.base == "zipvoice" { "reference.wav" } else { "voice.bin" };
        let meta = serde_json::json!({"format":"cmb-voice/1", "name":self.name, "file":file,
            "transcript":self.words, "sha256":self.sha256});
        let mut zip = ZipWriter::new(fs::File::create_new(output)?);
        let options = SimpleFileOptions::default().compression_method(CompressionMethod::Stored);
        zip.start_file("voice.json", options)?;
        zip.write_all(&serde_json::to_vec(&meta)?)?;
        zip.start_file(file, options)?;
        zip.write_all(&data)?;
        zip.finish()?.sync_all()?;
        Ok(())
    }

    pub(super) fn verify(&self, dir: &Path) -> Result<Vec<u8>> {
        let data = fs::read(dir.join("data"))?;
        ensure!(format!("{:x}", Sha256::digest(&data)) == self.sha256);
        Ok(data)
    }
}
