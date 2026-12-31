//! Same short-window time stretching as the web reader. Resample for pitch,
//! then overlap matching frames to restore the exact requested duration.
use anyhow::{Result, ensure};

fn stretch(input: &[f32], length: usize, rate: usize) -> Vec<f32> {
    if length == input.len() { return input.to_vec(); }
    let hop = rate * 16 / 1000;
    let radius = hop * 55 / 100;
    let stride = (rate / 12000).max(1);
    let mut out = vec![0f32; length];
    for pos in (0..length).step_by(hop) {
        let width = (length - pos).min(hop*2).min(input.len());
        let end = input.len()-width;
        let target = (pos * input.len() / length).min(end);
        let mut start = target;
        if pos > 0 && width > hop {
            let mut best = f32::NEG_INFINITY;
            for at in (target.saturating_sub(radius)..=(target+radius).min(end)).step_by(stride) {
                let mut power = 1e-10_f32;
                let mut dot = 0.0;
                for i in (0..hop).step_by(stride*4) {
                    let sample = input[at+i];
                    power += sample*sample;
                    dot += sample*out[pos+i];
                }
                let score = dot/power.sqrt() - at.abs_diff(target) as f32*1e-6;
                if score > best { best = score; start = at; }
            }
        }
        for i in 0..width {
            let fade = if pos > 0 && i < hop { i as f32 / hop as f32 } else { 1.0 };
            out[pos+i] += (input[start+i] - out[pos+i])*fade;
        }
    }
    out
}

pub(super) fn wave(pcm: &[i16], rate: u32, speed: f32, pitch: f32) -> Result<Vec<u8>> {
    ensure!(!pcm.is_empty() && pcm.len() <= rate as usize*40);
    let length = (pcm.len() as f32 / speed).round() as usize;
    let size = (length*2) as u32;
    let mut wav = Vec::with_capacity(44+length*2);
    wav.extend_from_slice(b"RIFF");
    wav.extend_from_slice(&(size+36).to_le_bytes());
    wav.extend_from_slice(b"WAVEfmt \x10\0\0\0\x01\0\x01\0");
    wav.extend_from_slice(&rate.to_le_bytes());
    wav.extend_from_slice(&(rate*2).to_le_bytes());
    wav.extend_from_slice(b"\x02\0\x10\0data");
    wav.extend_from_slice(&size.to_le_bytes());
    if speed == 1.0 && pitch == 1.0 {
        for sample in pcm { wav.extend_from_slice(&sample.to_le_bytes()); }
    } else {
        let mut shifted = Vec::with_capacity((pcm.len() as f32/pitch).ceil() as usize);
        for i in 0..(pcm.len() as f32/pitch).ceil() as usize {
            let pos = i as f32*pitch;
            let j = (pos as usize).min(pcm.len()-1);
            let left = pcm[j] as f32;
            let right = pcm[(j+1).min(pcm.len()-1)] as f32;
            shifted.push(left+(right-left)*pos.fract());
        }
        for s in stretch(&shifted, length, rate as usize) {
            wav.extend_from_slice(&(s as i16).to_le_bytes());
        }
    }
    Ok(wav)
}
