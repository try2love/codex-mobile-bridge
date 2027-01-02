//! ZipVoice processes the reference at every step. A pause can end a
//! shorter prompt only if both the transcript and speaking rate agree.
use super::spoken::is_han;
use std::ffi::CString;

pub(super) struct Prefix {
    pub samples: usize,
    pub phones: Vec<CString>,
}

// A long reference can cost more than the new phrase itself. In mixed
// speech only take a substantial saving. Keep full context for English.
pub(super) fn can_shorten(text: &str, samples: usize, full: usize) -> bool {
    if !text.chars().any(is_han) { return false; }
    let allow_latin = samples * 5 <= full * 3;
    text.chars().all(|c| !c.is_alphabetic() || is_han(c) || (allow_latin && c.is_ascii_alphabetic()))
}

// Spend an extra decoder step only where the two dictionaries meet.
pub(super) fn steps(text: &str) -> i32 {
    if super::spoken::mixed(text) { 3 } else { 2 }
}

// ZipVoice estimates the length of the next phrase from the reference.
// Keep a margin for quiet consonants, without counting long recording pads.
pub(super) fn prepare(audio: &mut Vec<f32>, rate: usize, phones: &[CString]) -> Option<Prefix> {
    let frame = rate / 100;
    let levels: Vec<_> = audio.chunks(frame).map(|chunk| {
        (chunk.iter().map(|s| s*s).sum::<f32>() / chunk.len() as f32).sqrt()
    }).collect();
    let peak = levels.iter().copied().fold(0.0, f32::max);
    let quiet = (0.021 * peak).clamp(0.001, 0.012);
    let padding = |count: usize| if count >= 20 { count - 9 } else { 0 };
    let lead = padding(levels.iter().position(|&v| v > quiet)?);
    let tail = padding(levels.iter().rev().position(|&v| v > quiet)?);
    if audio.len() < 2 * rate + (lead + tail) * frame { return None; }
    audio.truncate(audio.len() - tail * frame);
    audio.drain(..lead * frame);
    if audio.len() < 4 * rate { return None; }
    let levels = &levels[lead..levels.len() - tail];
    // Word separators help English articulation but don't count as spoken
    // sounds when estimating a pause for a Chinese prompt.
    let mut phones: Vec<_> = phones.iter().filter(|p| p.as_bytes() != b" ").cloned().collect();
    if phones.is_empty() { return None; }
    let stops: Vec<_> = phones[..phones.len()-1].iter().enumerate()
        .filter(|(_, p)| matches!(p.as_bytes(), b"," | b"." | b"!" | b"?" | b";"))
        .map(|(i, _)| i+1).collect();
    if stops.is_empty() { return None; }

    let mut pauses = Vec::new();
    let mut start = 0;
    for (i, level) in levels.iter().enumerate() {
        if *level > quiet {
            if start > 0 && i - start >= 18 { pauses.push((start, i)); }
            start = i + 1;
        }
    }
    if stops.len() != pauses.len() { return None; }
    for (count, (start, end)) in stops.into_iter().zip(pauses) {
        // Allow up to 5% cadence variation, but never cut outside a real
        // pause or within 50 ms of a word. Keep two seconds of the voice.
        let predicted = audio.len() * count / phones.len();
        let samples = predicted.clamp((start + 5) * frame, (end - 5) * frame);
        if (2*rate..=7*rate/2).contains(&samples)
            && samples <= audio.len()*3/4 && samples.abs_diff(predicted) <= predicted / 20 {
            phones.truncate(count);
            return Some(Prefix { samples, phones });
        }
    }
    None
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn only_mixed_speech_uses_the_extra_step() {
        assert_eq!(steps("检查 18.5% 的进度。"), 2);
        assert_eq!(steps("Hello World 2027"), 2);
        assert_eq!(steps("先打开Settings然后返回。"), 3);
        assert_eq!(steps("Hello World 后继续。"), 3);
    }

    #[test]
    fn mixed_speech_requires_a_substantial_aligned_cut() {
        assert!(can_shorten("请检查进度，已经完成 80%。", 7, 10));
        assert!(can_shorten("请打开 App。", 6, 10));
        assert!(!can_shorten("请打开 App。", 7, 10));
        for text in ["hello", "点击 α 进入", "点击 α App 进入", "2027"] {
            assert!(!can_shorten(text, 4, 10));
        }
    }

    #[test]
    fn only_external_padding_can_be_trimmed_and_two_seconds_must_remain() {
        let mut audio = vec![0.0; 3 * 16000];
        audio[6400..20800].fill(0.2);
        audio[28800..43200].fill(0.2);
        let original = audio.clone();
        assert!(prepare(&mut audio, 16000, &[]).is_none());
        assert_eq!(audio, original[6400-1440..43200+1440]);
        let mut short = original[..32000].to_vec();
        assert!(prepare(&mut short, 16000, &[]).is_none());
        assert_eq!(short, original[..32000]);
    }

    #[test]
    fn a_nearby_pause_can_absorb_small_timing_errors_without_cutting_speech() {
        let phones = ["a", ",", "b", "."].map(|s| CString::new(s).unwrap());
        let mut audio = vec![0.2; 80_000];
        audio[40_800..45_600].fill(0.0);
        let prefix = prepare(&mut audio, 16000, &phones).unwrap();
        assert_eq!((prefix.samples, prefix.phones.len()), (41_600, 2));
        audio[40_800..41_600].fill(0.2);
        assert!(prepare(&mut audio, 16000, &phones).is_none());
    }

    #[test]
    fn both_text_and_silence_must_agree_at_the_natural_speed() {
        let phones: Vec<_> = ["a"," ","b","c",",","d","e","f","."].map(|s| CString::new(s).unwrap()).into();
        let mut audio = vec![0.2; 80_000];
        assert!(prepare(&mut audio, 16000, &phones).is_none());
        audio[37_000..43_000].fill(0.);
        let prefix = prepare(&mut audio, 16000, &phones).unwrap();
        assert_eq!((prefix.samples, prefix.phones.len()), (40000, 4));
        assert_eq!(prefix.phones.last().unwrap().as_bytes(), b",");
        audio[10_000..15_000].fill(0.);
        assert!(prepare(&mut audio, 16000, &phones).is_none());
        audio[37_000..43_000].fill(0.2);
        assert!(prepare(&mut audio, 16000, &phones).is_none());
        audio.truncate(32000);
        assert!(prepare(&mut audio, 16000, &phones).is_none());
    }
}
