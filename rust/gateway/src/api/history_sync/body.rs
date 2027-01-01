//! Hints suppress only text that this authorized, version-checked read already
//! selected. Resolve file references before removing any offered prefixes.
use serde_json::{Value, json};
use sha2::{Digest, Sha256};
use std::collections::BTreeMap;

pub(super) fn prefix(row: &mut Value, query: &super::Query) -> usize {
    let Some(key) = row["key"].as_str() else {
        return 0;
    };
    let Some(hint) = query.prefixes.get(key) else {
        return 0;
    };
    if !matches!(row["role"].as_str(), Some("user" | "assistant"))
        || row["bodyHash"].as_str().is_none()
    {
        return 0;
    }
    let text = row["text"].as_str().unwrap_or_default();
    let head: String = text.chars().take(hint.count).collect();
    if head.chars().count() != hint.count
        || hex::encode(&Sha256::digest(head.as_bytes())[..12]) != hint.hash
    {
        return 0;
    }
    let base = (row["bodyChars"].as_u64() == Some(hint.chars as u64)
        && row["bodyHash"] == hint.body_hash)
        .then(|| query.known[key].clone());
    let rest = text[head.len()..].to_owned();
    row["textOffset"] = json!(hint.count);
    row["text"] = json!(rest);
    if let Some(base) = base {
        row["bodyBase"] = json!(base);
    }
    head.len()
}

pub(super) fn pack(page: &mut Value, reuse: &BTreeMap<usize, (usize, String)>) {
    if reuse.is_empty() {
        return;
    }
    let Some(text) = page["text"].as_str() else {
        return;
    };
    let mut output = String::new();
    let mut kept = Vec::new();
    let mut saved = 0;
    let mut chars = text.chars().peekable();
    while chars.peek().is_some() {
        let part: String = chars.by_ref().take(16_000).collect();
        let mut count = 0;
        let mut bytes = 0;
        if let Some((offered, hash)) = reuse.get(&kept.len()) {
            let prefix: String = part.chars().take(*offered).collect();
            if prefix.chars().count() == *offered
                && hex::encode(&Sha256::digest(prefix.as_bytes())[..12]) == *hash
            {
                count = *offered;
                bytes = prefix.len();
            }
        }
        kept.push(count);
        saved += bytes;
        output.push_str(&part[bytes..]);
    }
    if saved > 0 {
        page["text"] = json!(output);
        page["kept"] = json!(kept);
        page["reusedBytes"] = json!(saved);
    }
}
