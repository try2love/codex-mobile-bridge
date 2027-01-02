//! ZipVoice processes the reference at every step. A pause can end a
//! shorter prompt only if both the transcript and speaking rate agree.
use super::spoken::is_han;
use std::ffi::CString;

pub(super) struct Prefix {
    pub samples: usize,
    pub phones: Vec<CString>,
}

// English articulation suffers with shorter references, even in mixed text.
pub(super) fn can_shorten(text: &str) -> bool {
    text.chars().any(is_han) && !text.chars().any(|c| c.is_alphabetic() && !is_han(c))
}

// Spend an extra decoder step only where the two dictionaries meet.
pub(super) fn steps(text: &str) -> i32 {
    if text.bytes().any(|b| b.is_ascii_alphabetic()) && text.chars().any(is_han) { 3 } else { 2 }
}

pub(super) fn aligned(audio: &[f32], rate: usize, phones: &[CString]) -> Option<Prefix> {
    if audio.len() < 4 * rate { return None; }
    // Word separators help English articulation but don't count as spoken
    // sounds when estimating a pause for a Chinese prompt.
    let mut phones: Vec<_> = phones.iter().filter(|p| p.as_bytes() != b" ").cloned().collect();
    if phones.is_empty() { return None; }
    let stops: Vec<_> = phones[..phones.len()-1].iter().enumerate()
        .filter(|(_, p)| matches!(p.as_bytes(), b"," | b"." | b"!" | b"?" | b";"))
        .map(|(i, _)| i+1).collect();
    if stops.is_empty() { return None; }

    // Use 10 ms RMS windows and a quiet threshold relative to the peak.
    let frame = rate / 100;
    let levels: Vec<_> = audio.chunks(frame).map(|chunk| {
        (chunk.iter().map(|s| s*s).sum::<f32>() / chunk.len() as f32).sqrt()
    }).collect();
    let peak = levels.iter().copied().fold(0.0, f32::max);
    let quiet = (0.021 * peak).clamp(0.001, 0.012);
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
        // Preserve samples per phone. Leave a margin on both sides of
        // the cut, and keep at least two seconds of the original speaker.
        let samples = audio.len() * count / phones.len();
        if (2*rate..=7*rate/2).contains(&samples)
            && samples <= audio.len()*3/4 && ((start+5)*frame..=(end-5)*frame).contains(&samples) {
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
    fn keep_full_reference_for_foreign_and_mixed_speech() {
        assert!(can_shorten("请检查进度，已经完成 80%。"));
        for text in ["hello", "请打开 App。", "点击 α 进入", "2027"] {
            assert!(!can_shorten(text));
        }
    }

    #[test]
    fn both_text_and_silence_must_agree_at_the_natural_speed() {
        let phones: Vec<_> = ["a"," ","b","c",",","d","e","f","."].map(|s| CString::new(s).unwrap()).into();
        let mut audio = vec![0.2; 80_000];
        assert!(aligned(&audio, 16000, &phones).is_none());
        audio[37_000..43_000].fill(0.);
        let prefix = aligned(&audio, 16000, &phones).unwrap();
        assert_eq!((prefix.samples, prefix.phones.len()), (40000, 4));
        assert_eq!(prefix.phones.last().unwrap().as_bytes(), b",");
        audio[10_000..15_000].fill(0.);
        assert!(aligned(&audio, 16000, &phones).is_none());
        audio[37_000..43_000].fill(0.2);
        assert!(aligned(&audio, 16000, &phones).is_none());
        assert!(aligned(&audio[..32000], 16000, &phones).is_none());
    }
}
