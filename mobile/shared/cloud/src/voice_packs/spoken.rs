//! ZipVoice only speaks tokens present in its two pronunciation dictionaries.
//! Expand at the engine boundary so storage, captions and highlighting keep
//! the original text and other engines keep their own normalization rules.
use std::{collections::HashMap, ffi::CString, fs, io, path::Path};

pub(super) fn is_han(c: char) -> bool {
    matches!(c, '\u{3400}'..='\u{9fff}')
}

pub(super) fn mixed(text: &str) -> bool {
    text.bytes().any(|b| b.is_ascii_alphabetic()) && text.chars().any(is_han)
}

// ZipVoice accepts phonemes directly. Index the verified text once instead
// of building a second dictionary with one allocation per phoneme at startup.
#[derive(Default)]
pub(super) struct Lexicon {
    data: String,
    offsets: HashMap<Box<str>, usize>,
    longest: usize,
}

// A model can insert a long near-silent gap at a language boundary.
// Shorten only the middle, keeping both word edges and any final release.
fn shorten_gaps(samples: &mut Vec<i16>, rate: usize, pause_ms: usize) {
    let keep = rate * pause_ms / 1000;
    let mut start = 0;
    let (mut read, mut write) = (0, 0);
    for i in 0..samples.len() {
        if samples[i].unsigned_abs() < 96 { continue; }
        if start > 0 && i - start > keep + rate * 80 / 1000 {
            let end = start + keep / 2;
            samples.copy_within(read..end, write);
            write += end - read;
            read = i - keep / 2;
        }
        start = i + 1;
    }
    if read > 0 {
        samples.copy_within(read.., write);
        samples.truncate(write + samples.len() - read);
    }
}

// Reference voices can finish on a non-zero sample with no release at all.
// Smooth the join and count existing quiet samples toward the breathing pause.
pub(super) fn finish_clause(samples: &mut Vec<i16>, rate: usize, text: &str) {
    // Only trim the quiet lead-in. Leave a margin for soft consonants.
    if let Some(onset) = samples.iter().position(|s| s.unsigned_abs() > 48) {
        samples.drain(..onset.saturating_sub(rate / 30));
    }
    let end = text.trim_end_matches(['”', '’', '"', '\'', '」', '』', '）', ')', '】', ']']);
    if mixed(text) {
        let marks = ['，', '、', '；', '：', ',', ';', ':', '。', '！', '？', '.', '!', '?', '…'];
        let clause = end.trim_end_matches(marks);
        shorten_gaps(samples, rate, if clause.contains(marks) { 260 } else { 160 });
    }
    let pause_ms = match end.chars().next_back() {
        Some('。' | '！' | '？' | '.' | '!' | '?' | '…') => 150,
        Some('，' | '、' | '；' | '：' | ',' | ';' | ':') => 85,
        _ => 0,
    };
    let fade = (rate / 300).min(samples.len());
    for (i, value) in samples.iter_mut().rev().take(fade).enumerate() {
        *value = (*value as i32 * i as i32 / fade as i32) as i16;
    }
    let target = rate * pause_ms / 1000;
    let quiet = samples.iter().rev().take(target).take_while(|s| s.unsigned_abs() < 160).count();
    samples.resize(samples.len() + target - quiet, 0);
}

impl Lexicon {
    pub(super) fn open(dir: &Path) -> io::Result<Self> {
        let mut lex = Self::default();
        lex.add(&fs::read_to_string(dir.join("lexicon-en-us.txt"))?, " || ");
        lex.add(&fs::read_to_string(dir.join("lexicon.txt"))?, " ");
        lex.add(include_str!("../../voice/zh-phrases.txt"), " ");
        Ok(lex)
    }

    fn add(&mut self, data: &str, separator: &str) {
        self.offsets.reserve(data.lines().count());
        self.data.reserve(data.len());
        for line in data.lines().filter(|s| !s.starts_with('#')) {
            let Some((word, phones)) = line.split_once(separator) else { continue };
            if word.is_empty() || phones.is_empty() { continue; }
            self.longest = self.longest.max(word.len());
            self.offsets.insert(word.to_ascii_lowercase().into(), self.data.len());
            self.data.push_str(phones);
            self.data.push('\n');
        }
    }

    // Match the longest phrase, without taking the start of an English word.
    fn lookup(&self, rest: &str) -> Option<(usize, &str)> {
        let prefix = &rest[..rest.floor_char_boundary(self.longest)];
        for (start, last) in prefix.char_indices().rev() {
            let end = start + last.len_utf8();
            if last.is_ascii_alphabetic() && rest[end..].starts_with(|c: char| c.is_ascii_alphabetic()) {
                continue;
            }
            if let Some(&index) = self.offsets.get(&rest[..end]) {
                return Some((end, self.data[index..].split_once('\n')?.0));
            }
        }
        None
    }

    // The pack uses Pinyin syllables (e.g. ao3) and IPA code points (e.g. iː).
    fn append(part: &mut Vec<CString>, phones: &str) -> io::Result<()> {
        for phone in phones.split_ascii_whitespace() {
            if phone.ends_with(|c: char| c.is_ascii_alphanumeric()) {
                part.push(CString::new(phone)?);
            } else {
                for ch in phone.chars() { part.push(CString::new(ch.to_string())?); }
            }
        }
        Ok(())
    }

    pub(super) fn phones(&self, text: &str, limit: usize) -> io::Result<Vec<Vec<CString>>> {
        let input = self.expand(text);
        let word_spaces = input.bytes().any(|b| b.is_ascii_alphabetic());
        let mut rest = input.as_str();
        let mut parts = Vec::new();
        let mut part = Vec::new();
        let mut pause = 0;
        let mut word_group = 0;
        while let Some(c) = rest.chars().next() {
            let mut consumed = c.len_utf8();
            let punct = match c {
                '，' | '、' | '：' | ':' | ',' => ",",
                '；' | ';' => ";",
                '。' | '.' => ".",
                '！' | '!' => "!",
                '？' | '?' => "?",
                '…' => ".",
                _ => "",
            };
            if !punct.is_empty() && pause != part.len() {
                part.push(CString::new(punct)?);
                pause = part.len();
            } else if word_spaces && c == ' ' && pause != part.len() {
                // A change of language is a word boundary, not punctuation.
                // Remember where a run of Latin words began in case it doesn't fit.
                let left = &input[..input.len()-rest.len()];
                if left.ends_with(is_han) && rest[1..].starts_with(|c: char| c.is_ascii_alphabetic()) {
                    word_group = part.len();
                }
                part.push(CString::new(" ")?);
            } else if c.is_alphanumeric() && let Some((bytes, phones)) = self.lookup(rest) {
                consumed = bytes;
                let before = part.len();
                Self::append(&mut part, phones)?;
                // The native token API has no word cap, including for expanded numbers.
                if part.len() > limit && before != 0 {
                    // Prefer a real pause. Otherwise leave the foreign phrase
                    // with the words that follow it, within the same phone budget.
                    let cut = [pause, word_group].into_iter()
                        .find(|&at| at >= limit.div_ceil(2) && part.len()-at <= limit).unwrap_or(before);
                    let mut tail = part.split_off(cut);
                    if tail.first().is_some_and(|p| p.as_bytes() == b" ") { tail.remove(0); }
                    if part.last().is_some_and(|p| p.as_bytes() == b" ") { part.pop(); }
                    parts.push(std::mem::replace(&mut part, tail));
                    pause = 0;
                    word_group = 0;
                }
            }
            rest = &rest[consumed..];
        }
        if !part.is_empty() { parts.push(part); }
        Ok(parts)
    }

    fn english(&self, word: &str) -> String {
        let lower = word.to_ascii_lowercase();
        if word.len() <= 4 && word.bytes().all(|b| b.is_ascii_uppercase()) {
            return lower.chars().map(|c| c.to_string()).collect::<Vec<_>>().join(" ");
        }
        if self.offsets.contains_key(lower.as_str()) { return lower; }
        // Split camelCase and acronyms at case boundaries. For a word
        // the installed dictionary cannot say, read the letters instead.
        let bytes = word.as_bytes();
        for i in 1..bytes.len() {
            if bytes[i].is_ascii_uppercase() && (bytes[i-1].is_ascii_lowercase()
                || bytes.get(i+1).is_some_and(u8::is_ascii_lowercase)) {
                return format!("{} {}", self.english(&word[..i]), self.english(&word[i..]));
            }
        }
        lower.chars().map(|c| c.to_string()).collect::<Vec<_>>().join(" ")
    }

    pub(super) fn expand(&self, input: &str) -> String {
        let zh = input.chars().any(is_han)
            || !input.bytes().any(|c| c.is_ascii_alphabetic());
        let mut text = String::new();
        let input = input.chars().map(|c| match c {
            '０'..='９' => char::from(b'0' + (c as u32 - '０' as u32) as u8),
            '％' => '%', '．' => '.', _ => c
        }).collect::<String>();
        let mut rest = input.as_str();
        while let Some(c) = rest.chars().next() {
            if c.is_ascii_alphabetic() {
                let end = rest.find(|c:char| !c.is_ascii_alphabetic()).unwrap_or(rest.len());
                if !text.ends_with(char::is_whitespace) { text.push(' '); }
                text.push_str(&self.english(&rest[..end]));
                rest = &rest[end..];
                if rest.starts_with(char::is_alphanumeric) { text.push(' '); }
            } else if c.is_ascii_digit() {
                if zh && let Some((hour, minute, tail)) = time_of_day(rest) {
                    text.push_str(&chinese(hour));
                    text.push('点');
                    if minute > 0 {
                        if minute < 10 { text.push('零'); }
                        text.push_str(&chinese(minute));
                        text.push('分');
                    }
                    rest = tail;
                    continue;
                }
                let mut end = 1;
                let bytes = rest.as_bytes();
                while end < bytes.len() {
                    if bytes[end].is_ascii_digit() { end += 1; }
                    else if bytes[end] == b'.' && bytes.get(end + 1).is_some_and(u8::is_ascii_digit) { end += 1; }
                    else if bytes[end] == b',' && bytes.get(end + 1..end + 4).is_some_and(|d| d.iter().all(u8::is_ascii_digit))
                          && !bytes.get(end + 4).is_some_and(u8::is_ascii_digit) { end += 4; }
                    else { break; }
                }
                let number = rest[..end].replace(',', "");
                rest = &rest[end..];
                let percent = rest.starts_with('%');
                if percent { rest = &rest[1..]; }
                if !zh || text.ends_with(|c:char| c.is_ascii_alphabetic()) { text.push(' '); }
                if percent && zh { text.push_str("百分之"); }
                let version = number.matches('.').count() > 1;
                for (i, digits) in number.split('.').enumerate() {
                    if i > 0 { text.push_str(if zh { "点" } else { " point " }); }
                    if i > 0 || version || digits.len() > 4 || digits.starts_with('0') || rest.starts_with('年') {
                        let units = if zh { &ZH } else { &EN };
                        // Separate repeated leading zeros from the rest of an ID.
                        let zeros = digits.len() - digits.trim_start_matches('0').len();
                        for (k, digit) in digits.bytes().enumerate() {
                            if zh && k == zeros && zeros > 1 && i == 0 { text.push('，'); }
                            if k != 0 && !zh { text.push(' '); }
                            text.push_str(units[(digit - b'0') as usize]);
                        }
                    } else {
                        let value = digits.parse::<usize>().unwrap();
                        text.push_str(&if zh {chinese(value)} else {english(value)});
                    }
                }
                if percent && !zh { text.push_str(" percent"); }
                if !zh || rest.starts_with(|c:char| c.is_ascii_alphabetic()) { text.push(' '); }
            } else if (c == '-' || c == '−') && rest[c.len_utf8()..].starts_with(|c:char| c.is_ascii_digit())
                    && !input[..input.len()-rest.len()].ends_with(|c:char| c.is_ascii_alphanumeric()) {
                text.push_str(if zh { "负" } else { " minus " });
                rest = &rest[c.len_utf8()..];
            } else {
                text.push(c);
                rest = &rest[c.len_utf8()..];
            }
        }
        text.split_whitespace().collect::<Vec<_>>().join(" ")
    }
}

fn time_of_day(input: &str) -> Option<(usize, usize, &str)> {
    let (hours, rest) = input.split_once([':', '：'])?;
    if hours.len() > 2 { return None; }
    let hour: usize = hours.parse().ok()?;
    let minutes = rest.get(..2)?;
    if !minutes.bytes().all(|b| b.is_ascii_digit()) || rest[2..].starts_with(|c: char| c.is_ascii_digit()) {
        return None;
    }
    let minute: usize = minutes.parse().ok()?;
    (hour < 24 && minute < 60).then_some((hour, minute, &rest[2..]))
}

const ZH: [&str;10] = ["零","一","二","三","四","五","六","七","八","九"];
const EN: [&str;10] = ["zero","one","two","three","four","five","six","seven","eight","nine"];

fn chinese(n: usize) -> String {
    if n == 0 { return ZH[0].into(); }
    let mut result = String::new();
    let mut zero = false;
    for (power,suffix) in [(1000,"千"),(100,"百"),(10,"十"),(1,"")] {
        let digit = n / power % 10;
        if digit == 0 { zero = !result.is_empty(); continue; }
        if zero { result.push('零'); zero = false; }
        if !(digit == 1 && power == 10 && result.is_empty()) { result.push_str(ZH[digit]); }
        result.push_str(suffix);
    }
    result
}

fn english(n:usize) -> String {
    match n {
        0..=9 => EN[n].into(),
        10..=19 => ["ten","eleven","twelve","thirteen","fourteen","fifteen","sixteen","seventeen","eighteen","nineteen"][n-10].into(),
        _ => {
            let (prefix,rem) = if n>=1000 { (format!("{} thousand", EN[n/1000]), n%1000) }
                else if n>=100 { (format!("{} hundred",EN[n/100]),n%100) }
                else { (["twenty","thirty","forty","fifty","sixty","seventy","eighty","ninety"][n/10-2].into(),n%10) };
            if rem==0 {prefix} else {format!("{} {}",prefix,english(rem))}
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn match_phrases_and_ipa_without_splitting_words() {
        let mut words = Lexicon::default();
        words.add("行 x0 ing2\n行长 x0 ing2 zh0 ang3", " ");
        words.add("行长 h0 ang2 zh0 ang3", " ");
        words.add("a || ˈ e ɪ\nan || æ n\natom || æ t ə m\ni || aɪ\nam || ə m\ni am || aɪ æ m", " || ");
        let parts = words.phones("行长，I am an atom。", 9).unwrap();
        let tokens: Vec<Vec<_>> = parts.iter().map(|part| part.iter().map(|p| p.to_str().unwrap()).collect()).collect();
        assert_eq!(tokens, [vec!["h0","ang2","zh0","ang3",","], vec!["a","ɪ","æ","m"," ","æ","n"], vec!["æ","t","ə","m","."]]);
    }
    #[test]
    fn mixed_words_do_not_add_pauses_or_split_an_acronym() {
        let mut words = Lexicon::default();
        words.add("读 d0 u2\n完 w0 an2", " ");
        words.add("a || a\nb || b", " || ");
        let tokens = |limit| words.phones("读 AB 完", limit).unwrap().into_iter().flatten()
            .map(|s|s.into_string().unwrap()).collect::<Vec<_>>();
        assert_eq!(tokens(72), tokens(usize::MAX));
        assert_eq!(tokens(usize::MAX), ["d0","u2"," ","a"," ","b"," ","w0","an2"]);
        let pieces = |text, limit| words.phones(text, limit).unwrap().into_iter().map(|part|
            part.into_iter().map(|p|p.into_string().unwrap()).collect::<String>()).collect::<Vec<_>>();
        assert_eq!(pieces("读AB完", 72), ["d0u2 a b w0an2"]);
        assert_eq!(pieces("读 AB，完", 72), ["d0u2 a b,w0an2"]);
        assert_eq!(pieces("读读读读AB完", 10), ["d0u2d0u2d0u2d0u2", "a b w0an2"]);
    }

    #[test]
    fn punctuation_runs_never_form_a_sentence_or_displace_digits() {
        let mut words = Lexicon::default();
        words.add("零 l0 ing2\n一 y0 i1\n二 er4", " ");
        let parts = words.phones("……0012！！！。。。。0012", 8).unwrap();
        let tokens: Vec<_> = parts.iter().flatten().map(|p| p.to_str().unwrap()).collect();
        assert_eq!(parts.len(), 2);
        assert_eq!(tokens, ["l0","ing2","l0","ing2",",","y0","i1","er4","!",
            "l0","ing2","l0","ing2",",","y0","i1","er4"]);
        assert!(words.phones("…！？", 8).unwrap().is_empty());
        let long = words.phones(&"01".repeat(18), 12).unwrap();
        assert_eq!(long.iter().map(Vec::len).sum::<usize>(), 72);
        assert!(long.iter().all(|part| part.len() <= 12));
    }
    #[test]
    fn only_shorten_long_quiet_intervals_within_mixed_speech() {
        let mut audio = vec![0i16; 24000];
        for i in [0, 9600, 10000, 19600] { audio[i] = 500; }
        audio[1] = -77;
        audio[9599] = 70;
        audio[9999] = -86;
        audio[19601] = 35;
        let mut short = audio.clone();
        finish_clause(&mut short, 16000, "打开 Settings 后继续");
        let kept = [&audio[..1281], &audio[8320..11281], &audio[18320..]].concat();
        assert_eq!(short, kept);
        let mut marked = audio.clone();
        finish_clause(&mut marked, 16000, "打开 Settings，继续");
        assert_eq!(marked.len(), short.len() + 3200);
        let mut plain = audio.clone();
        finish_clause(&mut plain, 16000, "没有切换语言");
        assert_eq!(plain, audio);
    }

    #[test]
    fn punctuation_releases_once_and_word_splits_do_not_add_silence() {
        let mut samples = vec![4000; 2400];
        finish_clause(&mut samples, 24000, "继续");
        assert_eq!(samples.len(), 2400);
        assert_eq!(samples.last(), Some(&0));
        finish_clause(&mut samples, 24000, "继续，");
        assert!((4300..=4440).contains(&samples.len()));
        finish_clause(&mut samples, 24000, "继续！”");
        assert!((5800..=6000).contains(&samples.len()));
        let mut silent = vec![0; 8000];
        finish_clause(&mut silent, 24000, "okay.");
        assert_eq!(silent.len(), 8000);
        silent.extend([100, 500, 600]);
        finish_clause(&mut silent, 24000, "连续");
        assert_eq!(silent.len(), 803);
    }
    #[test]
    fn speak_mixed_text_without_swallowing_unknown_words_or_numbers() {
        let mut words = Lexicon::default();
        words.add("open || o\nai || a\napi || a\nhello || h\nv || v", " || ");
        assert_eq!(words.expand("完成８０％，35.60 元"),"完成百分之八十，三十五点六零 元");
        assert_eq!(words.expand("2027年10月，1,008条"),"二零二七年十月，一千零八条");
        assert_eq!(words.expand("OpenAI API 2027"), "open a i a p i two thousand twenty seven");
        assert_eq!(words.expand("请在12:30或0：05查看"),"请在十二点三十分或零点零五分查看");
        assert_eq!(words.expand("Hello, 25.5% XYZ"),"hello, twenty five point five percent x y z");
        assert_eq!(words.expand("v1.02.4"),"v one point zero two point four");
        assert_eq!(words.expand("−0.25"), "负零点二五");
        assert_eq!(words.expand("编号 0086，123456"), "编号 零零，八六，一二三四五六");
        assert_eq!(words.expand("5,001,002"), "五零零一零零二");
    }
}
