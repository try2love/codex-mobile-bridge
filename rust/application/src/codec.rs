use anyhow::{Result, anyhow, bail, ensure};
use std::{
    collections::BTreeMap,
    fs,
    io::Write,
    path::{Path, PathBuf},
};
use uuid::Uuid;

#[derive(Clone, Debug, PartialEq)]
pub enum JsonValue {
    Null,
    Bool(bool),
    Int(i64),
    Float(f64),
    Str(String),
    Array(Vec<JsonValue>),
    Object(BTreeMap<String, JsonValue>),
}

impl Eq for JsonValue {}

impl JsonValue {
    pub fn as_object(&self) -> Option<&BTreeMap<String, JsonValue>> {
        match self {
            Self::Object(map) => Some(map),
            _ => None,
        }
    }

    pub fn as_object_mut(&mut self) -> Option<&mut BTreeMap<String, JsonValue>> {
        match self {
            Self::Object(map) => Some(map),
            _ => None,
        }
    }

    pub fn as_array(&self) -> Option<&[JsonValue]> {
        match self {
            Self::Array(items) => Some(items),
            _ => None,
        }
    }

    pub fn as_str(&self) -> Option<&str> {
        match self {
            Self::Str(text) => Some(text),
            _ => None,
        }
    }

    pub fn as_bool(&self) -> Option<bool> {
        match self {
            Self::Bool(flag) => Some(*flag),
            _ => None,
        }
    }

    pub fn as_i64(&self) -> Option<i64> {
        match self {
            Self::Int(number) => Some(*number),
            _ => None,
        }
    }

    pub fn parse(input: &str) -> Result<Self> {
        let mut parser = Parser {
            bytes: input.as_bytes(),
            index: 0,
        };
        let value = parser.parse_value(0)?;
        parser.skip_whitespace();
        ensure!(parser.index == parser.bytes.len(), "trailing JSON data");
        Ok(value)
    }

    pub fn to_compact_string(&self) -> String {
        let mut out = String::new();
        self.write_compact(&mut out);
        out
    }

    pub fn to_pretty_string(&self) -> String {
        let mut out = String::new();
        self.write_pretty(&mut out, 0);
        out.push('\n');
        out
    }

    fn write_compact(&self, out: &mut String) {
        match self {
            Self::Null => out.push_str("null"),
            Self::Bool(true) => out.push_str("true"),
            Self::Bool(false) => out.push_str("false"),
            Self::Int(number) => out.push_str(&number.to_string()),
            Self::Float(number) => {
                if number.is_finite() {
                    out.push_str(&number.to_string());
                } else {
                    out.push_str("null");
                }
            }
            Self::Str(text) => write_escaped_str(out, text),
            Self::Array(items) => {
                out.push('[');
                for (index, item) in items.iter().enumerate() {
                    if index > 0 {
                        out.push(',');
                    }
                    item.write_compact(out);
                }
                out.push(']');
            }
            Self::Object(map) => {
                out.push('{');
                for (index, (key, value)) in map.iter().enumerate() {
                    if index > 0 {
                        out.push(',');
                    }
                    write_escaped_str(out, key);
                    out.push(':');
                    value.write_compact(out);
                }
                out.push('}');
            }
        }
    }

    fn write_pretty(&self, out: &mut String, indent: usize) {
        match self {
            Self::Array(items) if items.is_empty() => out.push_str("[]"),
            Self::Array(items) => {
                out.push_str("[\n");
                for (index, item) in items.iter().enumerate() {
                    if index > 0 {
                        out.push_str(",\n");
                    }
                    for _ in 0..indent + 2 {
                        out.push(' ');
                    }
                    item.write_pretty(out, indent + 2);
                }
                out.push('\n');
                for _ in 0..indent {
                    out.push(' ');
                }
                out.push(']');
            }
            Self::Object(map) if map.is_empty() => out.push_str("{}"),
            Self::Object(map) => {
                out.push_str("{\n");
                for (index, (key, value)) in map.iter().enumerate() {
                    if index > 0 {
                        out.push_str(",\n");
                    }
                    for _ in 0..indent + 2 {
                        out.push(' ');
                    }
                    write_escaped_str(out, key);
                    out.push_str(": ");
                    value.write_pretty(out, indent + 2);
                }
                out.push('\n');
                for _ in 0..indent {
                    out.push(' ');
                }
                out.push('}');
            }
            _ => self.write_compact(out),
        }
    }
}

pub fn write_escaped_str(out: &mut String, text: &str) {
    out.push('"');
    for ch in text.chars() {
        match ch {
            '"' => out.push_str("\\\""),
            '\\' => out.push_str("\\\\"),
            '\u{0008}' => out.push_str("\\b"),
            '\u{000c}' => out.push_str("\\f"),
            '\n' => out.push_str("\\n"),
            '\r' => out.push_str("\\r"),
            '\t' => out.push_str("\\t"),
            c if (c as u32) < 0x20 => {
                let code = c as u32;
                out.push_str(&format!("\\u{code:04x}"));
            }
            c => out.push(c),
        }
    }
    out.push('"');
}

struct Parser<'a> {
    bytes: &'a [u8],
    index: usize,
}

impl<'a> Parser<'a> {
    fn skip_whitespace(&mut self) {
        while self.index < self.bytes.len()
            && matches!(self.bytes[self.index], b' ' | b'\t' | b'\r' | b'\n')
        {
            self.index += 1;
        }
    }

    fn peek(&self) -> Option<u8> {
        self.bytes.get(self.index).copied()
    }

    fn parse_value(&mut self, depth: usize) -> Result<JsonValue> {
        ensure!(depth <= 64, "JSON nesting depth exceeded");
        self.skip_whitespace();
        let byte = self.peek().ok_or_else(|| anyhow!("unexpected EOF"))?;
        match byte {
            b'n' => {
                self.expect_bytes(b"null")?;
                Ok(JsonValue::Null)
            }
            b't' => {
                self.expect_bytes(b"true")?;
                Ok(JsonValue::Bool(true))
            }
            b'f' => {
                self.expect_bytes(b"false")?;
                Ok(JsonValue::Bool(false))
            }
            b'"' => self.parse_string().map(JsonValue::Str),
            b'[' => self.parse_array(depth + 1),
            b'{' => self.parse_object(depth + 1),
            b'-' | b'0'..=b'9' => self.parse_number(),
            _ => bail!("invalid JSON token"),
        }
    }

    fn expect_bytes(&mut self, expected: &[u8]) -> Result<()> {
        let end = self.index.saturating_add(expected.len());
        ensure!(
            self.bytes.get(self.index..end) == Some(expected),
            "unexpected JSON literal"
        );
        self.index = end;
        Ok(())
    }

    fn parse_string(&mut self) -> Result<String> {
        self.expect_bytes(b"\"")?;
        let mut out = String::new();
        while self.index < self.bytes.len() {
            let start = self.index;
            while self.index < self.bytes.len() {
                let b = self.bytes[self.index];
                if b == b'"' || b == b'\\' {
                    break;
                }
                ensure!(b >= 0x20, "unescaped control character in JSON string");
                self.index += 1;
            }
            if self.index > start {
                let chunk = std::str::from_utf8(&self.bytes[start..self.index])
                    .map_err(|_| anyhow!("invalid UTF-8 in JSON string"))?;
                out.push_str(chunk);
            }
            let b = self.peek().ok_or_else(|| anyhow!("unterminated string"))?;
            if b == b'"' {
                self.index += 1;
                return Ok(out);
            }
            self.index += 1; // skip '\'
            let esc = self.peek().ok_or_else(|| anyhow!("unterminated escape"))?;
            self.index += 1;
            match esc {
                b'"' => out.push('"'),
                b'\\' => out.push('\\'),
                b'/' => out.push('/'),
                b'b' => out.push('\u{0008}'),
                b'f' => out.push('\u{000c}'),
                b'n' => out.push('\n'),
                b'r' => out.push('\r'),
                b't' => out.push('\t'),
                b'u' => {
                    let first = self.parse_hex_u16()?;
                    if (0xD800..=0xDBFF).contains(&first) {
                        self.expect_bytes(b"\\u")?;
                        let second = self.parse_hex_u16()?;
                        ensure!(
                            (0xDC00..=0xDFFF).contains(&second),
                            "invalid low surrogate in JSON string"
                        );
                        let code = 0x10000
                            + (((u32::from(first) - 0xD800) << 10) | (u32::from(second) - 0xDC00));
                        let ch = char::from_u32(code).ok_or_else(|| anyhow!("invalid scalar"))?;
                        out.push(ch);
                    } else {
                        ensure!(
                            !(0xDC00..=0xDFFF).contains(&first),
                            "unpaired low surrogate in JSON string"
                        );
                        let ch = char::from_u32(u32::from(first))
                            .ok_or_else(|| anyhow!("invalid scalar"))?;
                        out.push(ch);
                    }
                }
                _ => bail!("invalid escape sequence"),
            }
        }
        bail!("unterminated JSON string")
    }

    fn parse_hex_u16(&mut self) -> Result<u16> {
        let end = self.index.saturating_add(4);
        let raw = self
            .bytes
            .get(self.index..end)
            .ok_or_else(|| anyhow!("incomplete unicode escape"))?;
        let text = std::str::from_utf8(raw).map_err(|_| anyhow!("invalid hex escape"))?;
        let value = u16::from_str_radix(text, 16).map_err(|_| anyhow!("invalid hex escape"))?;
        self.index = end;
        Ok(value)
    }

    fn parse_array(&mut self, depth: usize) -> Result<JsonValue> {
        self.index += 1;
        self.skip_whitespace();
        let mut items = Vec::new();
        if self.peek() == Some(b']') {
            self.index += 1;
            return Ok(JsonValue::Array(items));
        }
        loop {
            items.push(self.parse_value(depth)?);
            self.skip_whitespace();
            match self.peek() {
                Some(b',') => self.index += 1,
                Some(b']') => {
                    self.index += 1;
                    return Ok(JsonValue::Array(items));
                }
                _ => bail!("expected ',' or ']' in JSON array"),
            }
        }
    }

    fn parse_object(&mut self, depth: usize) -> Result<JsonValue> {
        self.index += 1;
        self.skip_whitespace();
        let mut map = BTreeMap::new();
        if self.peek() == Some(b'}') {
            self.index += 1;
            return Ok(JsonValue::Object(map));
        }
        loop {
            self.skip_whitespace();
            let key = self.parse_string()?;
            self.skip_whitespace();
            self.expect_bytes(b":")?;
            let value = self.parse_value(depth)?;
            map.insert(key, value);
            self.skip_whitespace();
            match self.peek() {
                Some(b',') => self.index += 1,
                Some(b'}') => {
                    self.index += 1;
                    return Ok(JsonValue::Object(map));
                }
                _ => bail!("expected ',' or '}}' in JSON object"),
            }
        }
    }

    fn parse_number(&mut self) -> Result<JsonValue> {
        let start = self.index;
        if self.peek() == Some(b'-') {
            self.index += 1;
        }
        match self.peek() {
            Some(b'0') => {
                self.index += 1;
                ensure!(
                    !matches!(self.peek(), Some(b'0'..=b'9')),
                    "leading zero in JSON number"
                );
            }
            Some(b'1'..=b'9') => {
                self.index += 1;
                while matches!(self.peek(), Some(b'0'..=b'9')) {
                    self.index += 1;
                }
            }
            _ => bail!("invalid JSON number"),
        }
        let mut is_float = false;
        if self.peek() == Some(b'.') {
            is_float = true;
            self.index += 1;
            ensure!(
                matches!(self.peek(), Some(b'0'..=b'9')),
                "missing fractional digits"
            );
            while matches!(self.peek(), Some(b'0'..=b'9')) {
                self.index += 1;
            }
        }
        if matches!(self.peek(), Some(b'e' | b'E')) {
            is_float = true;
            self.index += 1;
            if matches!(self.peek(), Some(b'+' | b'-')) {
                self.index += 1;
            }
            ensure!(
                matches!(self.peek(), Some(b'0'..=b'9')),
                "missing exponent digits"
            );
            while matches!(self.peek(), Some(b'0'..=b'9')) {
                self.index += 1;
            }
        }
        let slice = std::str::from_utf8(&self.bytes[start..self.index])
            .map_err(|_| anyhow!("invalid number UTF-8"))?;
        if !is_float && let Ok(integer) = slice.parse::<i64>() {
            return Ok(JsonValue::Int(integer));
        }
        let number = slice
            .parse::<f64>()
            .map_err(|_| anyhow!("invalid float number"))?;
        ensure!(number.is_finite(), "non-finite JSON number");
        Ok(JsonValue::Float(number))
    }
}

pub type JsonSaver = Box<dyn Fn(&Path, &JsonValue) -> Result<()> + Send + Sync>;

pub fn default_private_json_saver() -> JsonSaver {
    Box::new(write_private_json)
}

pub fn read_json_object_or_empty(
    path: &Path,
    invalid_message: &str,
) -> Result<BTreeMap<String, JsonValue>> {
    match fs::read_to_string(path) {
        Ok(raw) => match JsonValue::parse(&raw) {
            Ok(JsonValue::Object(map)) => Ok(map),
            _ => bail!("{invalid_message}"),
        },
        Err(err) if err.kind() == std::io::ErrorKind::NotFound => Ok(BTreeMap::new()),
        Err(err) => Err(err.into()),
    }
}

pub fn write_private_json(path: &Path, value: &JsonValue) -> Result<()> {
    let parent = path
        .parent()
        .ok_or_else(|| anyhow!("target path has no parent directory"))?;
    create_private_dir_all(parent)?;
    let file_name = path
        .file_name()
        .and_then(|name| name.to_str())
        .unwrap_or("state.json");
    let temporary: PathBuf = parent.join(format!("{file_name}.{}.tmp", Uuid::new_v4().simple()));
    let data = value.to_pretty_string();
    let result = (|| -> Result<()> {
        let mut options = fs::OpenOptions::new();
        options.write(true).create_new(true);
        #[cfg(unix)]
        {
            use std::os::unix::fs::OpenOptionsExt;
            options.mode(0o600);
        }
        let mut file = options.open(&temporary)?;
        file.write_all(data.as_bytes())?;
        file.sync_all()?;
        drop(file);
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            fs::set_permissions(&temporary, fs::Permissions::from_mode(0o600))?;
        }
        fs::rename(&temporary, path)?;
        Ok(())
    })();
    if result.is_err() {
        let _ = fs::remove_file(&temporary);
    }
    result
}

pub fn create_private_dir_all(path: &Path) -> Result<()> {
    fs::create_dir_all(path)?;
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        fs::set_permissions(path, fs::Permissions::from_mode(0o700))?;
    }
    Ok(())
}

/// Pure FIPS 180-4 SHA-256 hex digest so `bridge-app` keeps its exact dependency whitelist.
pub fn sha256_hex(input: &[u8]) -> String {
    const K: [u32; 64] = [
        0x428a2f98, 0x71374491, 0xb5c0fbcf, 0xe9b5dba5, 0x3956c25b, 0x59f111f1, 0x923f82a4,
        0xab1c5ed5, 0xd807aa98, 0x12835b01, 0x243185be, 0x550c7dc3, 0x72be5d74, 0x80deb1fe,
        0x9bdc06a7, 0xc19bf174, 0xe49b69c1, 0xefbe4786, 0x0fc19dc6, 0x240ca1cc, 0x2de92c6f,
        0x4a7484aa, 0x5cb0a9dc, 0x76f988da, 0x983e5152, 0xa831c66d, 0xb00327c8, 0xbf597fc7,
        0xc6e00bf3, 0xd5a79147, 0x06ca6351, 0x14292967, 0x27b70a85, 0x2e1b2138, 0x4d2c6dfc,
        0x53380d13, 0x650a7354, 0x766a0abb, 0x81c2c92e, 0x92722c85, 0xa2bfe8a1, 0xa81a664b,
        0xc24b8b70, 0xc76c51a3, 0xd192e819, 0xd6990624, 0xf40e3585, 0x106aa070, 0x19a4c116,
        0x1e376c08, 0x2748774c, 0x34b0bcb5, 0x391c0cb3, 0x4ed8aa4a, 0x5b9cca4f, 0x682e6ff3,
        0x748f82ee, 0x78a5636f, 0x84c87814, 0x8cc70208, 0x90befffa, 0xa4506ceb, 0xbef9a3f7,
        0xc67178f2,
    ];
    let mut state: [u32; 8] = [
        0x6a09e667, 0xbb67ae85, 0x3c6ef372, 0xa54ff53a, 0x510e527f, 0x9b05688c, 0x1f83d9ab,
        0x5be0cd19,
    ];
    let bit_len = (input.len() as u64) * 8;
    let mut padded = Vec::with_capacity((input.len() + 9).div_ceil(64) * 64);
    padded.extend_from_slice(input);
    padded.push(0x80);
    while (padded.len() % 64) != 56 {
        padded.push(0);
    }
    padded.extend_from_slice(&bit_len.to_be_bytes());

    for chunk in padded.as_chunks::<64>().0 {
        let mut w = [0u32; 64];
        for (index, word) in chunk.as_chunks::<4>().0.iter().enumerate() {
            w[index] = u32::from_be_bytes(*word);
        }
        for index in 16..64 {
            let s0 = w[index - 15].rotate_right(7)
                ^ w[index - 15].rotate_right(18)
                ^ (w[index - 15] >> 3);
            let s1 = w[index - 2].rotate_right(17)
                ^ w[index - 2].rotate_right(19)
                ^ (w[index - 2] >> 10);
            w[index] = w[index - 16]
                .wrapping_add(s0)
                .wrapping_add(w[index - 7])
                .wrapping_add(s1);
        }
        let [mut a, mut b, mut c, mut d, mut e, mut f, mut g, mut h] = state;
        for index in 0..64 {
            let s1 = e.rotate_right(6) ^ e.rotate_right(11) ^ e.rotate_right(25);
            let ch = (e & f) ^ ((!e) & g);
            let temp1 = h
                .wrapping_add(s1)
                .wrapping_add(ch)
                .wrapping_add(K[index])
                .wrapping_add(w[index]);
            let s0 = a.rotate_right(2) ^ a.rotate_right(13) ^ a.rotate_right(22);
            let maj = (a & b) ^ (a & c) ^ (b & c);
            let temp2 = s0.wrapping_add(maj);
            h = g;
            g = f;
            f = e;
            e = d.wrapping_add(temp1);
            d = c;
            c = b;
            b = a;
            a = temp1.wrapping_add(temp2);
        }
        for (slot, delta) in state.iter_mut().zip([a, b, c, d, e, f, g, h]) {
            *slot = slot.wrapping_add(delta);
        }
    }

    let mut out = String::with_capacity(64);
    for word in state {
        out.push_str(&format!("{word:08x}"));
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn sha256_matches_fips_180_4_vectors() {
        assert_eq!(
            sha256_hex(b""),
            "e3b0c44298fc1c149afbf4c8996fb92427ae41e4649b934ca495991b7852b855"
        );
        assert_eq!(
            sha256_hex(b"abc"),
            "ba7816bf8f01cfea414140de5dae2223b00361a396177a9cb410ff61f20015ad"
        );
    }

    #[test]
    fn json_round_trip_and_surrogate_rejection() -> Result<()> {
        let parsed = JsonValue::parse("{\"a\":[1,true,null,\"中文\\n\\\"ok\\\"\"]}")?;
        let text = parsed.to_pretty_string();
        assert_eq!(JsonValue::parse(&text)?, parsed);
        assert!(JsonValue::parse("{\"bad\":\"\\ud800\"}").is_err());
        assert!(JsonValue::parse("{\"bad\":NaN}").is_err());
        Ok(())
    }
}
