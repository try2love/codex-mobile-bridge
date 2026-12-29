//! Only a matching published post can supply announcement text or a translation.
use super::{CODEX_SOURCE, GEMINI_SOURCE, MAX_AGE};
use serde_json::{Value, json};
use time::{OffsetDateTime, format_description::well_known::Rfc3339};

pub(super) fn timestamp(raw: &str) -> Option<f64> {
    let time = OffsetDateTime::parse(raw, &Rfc3339).ok()?;
    Some(time.unix_timestamp_nanos() as f64 / 1_000_000_000.0)
}

fn date(value: &Value) -> Option<f64> {
    timestamp(value.as_str()?).filter(|t| *t > 0.0)
}

fn text(value: &Value) -> Option<&str> {
    value.as_str().map(str::trim).filter(|s| !s.is_empty())
}

fn add_text(signal: &mut Value, post: &Value) {
    let Some(original) = text(&post["text"]) else {
        return;
    };
    signal["text"] = json!(original);
    if post["translation_status"] == "translated"
        && let Some(translation) = text(&post["localized_text"])
        && translation != original
    {
        signal["translation"] = json!({"locale":"zh","text":translation});
    }
}

fn post_id(id: &str) -> bool {
    (1..=20).contains(&id.len()) && id.bytes().all(|b| b.is_ascii_digit())
}

fn codex_post(raw: &str) -> Option<&str> {
    let path = raw
        .strip_prefix("https://x.com/")
        .or_else(|| raw.strip_prefix("https://twitter.com/"))?;
    let (author, id) = path.trim_end_matches('/').split_once("/status/")?;
    (author.eq_ignore_ascii_case("thsottiaux") && post_id(id)).then_some(id)
}

pub(super) fn codex(raw: &Value, now: f64) -> Option<Value> {
    let updated = date(&raw["updated_at"]).filter(|t| *t <= now + 60.0)?;
    let reset = date(&raw["last_reset_at"]).filter(|t| *t <= now + 60.0);
    let mut official = Value::Null;
    let signal = &raw["official_signal"];
    let at = date(&signal["at"]);
    let observed = at.unwrap_or(updated);
    let ends = date(&signal["window"]["end_at"]);
    if signal.as_object().is_some_and(|obj| !obj.is_empty())
        && observed <= now
        && reset.is_none_or(|t| observed > t)
        && ends.is_none_or(|t| t > now)
    {
        official = json!({"at":at,"endsAt":ends});
        if let Some(summary) = text(&signal["summary"]) {
            official["summary"] = json!(summary.chars().take(20_000).collect::<String>());
        }
        if let Some(url) = signal["url"].as_str().filter(|s| codex_post(s).is_some()) {
            official["url"] = json!(url);
        }
    }
    let probability = |key: &str| {
        raw["probabilities"][key]
            .as_f64()
            .filter(|n| (0.0..=100.0).contains(n))
    };
    let confidence = raw["confidence"]
        .as_str()
        .filter(|s| matches!(*s, "low" | "medium" | "high"));
    Some(
        json!({"state":"ready", "source":CODEX_SOURCE, "updatedAt":updated,
        "lastResetAt":reset, "officialSignal":official, "confidence":confidence,
        "probabilities":{"h24":probability("rounded_24h"),"h48":probability("rounded_48h")}}),
    )
}

pub(super) fn add_codex_post(signal: &mut Value, feed: &Value, now: f64) {
    let Some(id) = signal["url"].as_str().and_then(codex_post) else {
        return;
    };
    if feed["stale"] != false
        || !date(&feed["fetched_at"]).is_some_and(|t| (now - MAX_AGE..=now + 60.0).contains(&t))
    {
        return;
    }
    if let Some(post) = feed["tweets"].as_array().and_then(|posts| {
        posts.iter().find(|post| {
            post["id"].as_str() == Some(id)
                || post["id"].as_u64().is_some_and(|n| n.to_string() == id)
        })
    }) {
        add_text(signal, post);
    }
}

pub(super) fn gemini(raw: &Value, now: f64) -> Option<Value> {
    let data = &raw["data"];
    let checked = date(&data["checked_at"]).filter(|t| *t <= now + 60.0)?;
    let mut value = json!({"state":"ready", "source":GEMINI_SOURCE, "updatedAt":checked,
        "publishedAt":checked, "announcement":null});
    let post = data.get("latest_reset")?;
    if post.is_null() {
        return Some(value);
    }
    let source = &post["source"];
    let id = post["id"].as_str()?;
    let author = source["author"].as_str()?;
    let at = date(&post["announced_at"])?;
    if post["kind"] != "reset"
        || post["announced"] != true
        || !matches!(
            post["verification"].as_str(),
            Some("provisional" | "curated")
        )
        || at > now
        || at > checked + 60.0
        || source["type"] != "x_post"
        || !(1..=15).contains(&author.len())
        || !author
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || b == b'_')
        || !post_id(id)
        || source["url"] != format!("https://x.com/{author}/status/{id}")
    {
        return None;
    }
    let scope = match post["scope"].as_str() {
        Some("all" | "everyone" | "all plans, paid and free") => "all",
        Some("all paid tiers" | "all paid plans") => "paid",
        _ => "other",
    };
    value["announcement"] = json!({"at":at,"url":source["url"],"scope":scope,"provisional":post["verification"]=="provisional"});
    add_text(&mut value["announcement"], post);
    Some(value)
}
