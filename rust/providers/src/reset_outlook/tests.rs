use super::*;

const STAMP: &str = "2026-10-28T03:04:05Z";

#[test]
fn forecast_uses_only_matching_fresh_posts_and_valid_odds() {
    let now = parse::timestamp(STAMP).unwrap();
    let mut raw = json!({"updated_at":STAMP,"probabilities":{"rounded_24h":true,"rounded_48h":101},
        "official_signal":{"at":STAMP,"summary":"notice","url":"https://x.com/thsottiaux/status/42"}});
    let mut value = parse::codex(&raw, now).unwrap();
    assert_eq!(value["probabilities"], json!({"h24":null,"h48":null}));
    assert_eq!(value["lastResetAt"], Value::Null);
    let mut feed = json!({"fetched_at":STAMP,"stale":false,"tweets":[
        {"id":"41","text":"wrong post"},
        {"id":42,"text":"message","localized_text":"译文","translation_status":"translated"}]});
    let signal = &mut value["officialSignal"];
    parse::add_codex_post(signal, &feed, now + MAX_AGE + 1.0);
    assert_eq!(signal["text"], Value::Null);
    parse::add_codex_post(signal, &feed, now);
    assert_eq!(signal["text"], "message");
    assert_eq!(signal["translation"], json!({"locale":"zh","text":"译文"}));
    feed["tweets"][1]["translation_status"] = json!("pending");
    let mut change = parse::codex(&raw, now).unwrap();
    parse::add_codex_post(&mut change["officialSignal"], &feed, now);
    assert!(change["officialSignal"]["translation"].is_null());
    raw["official_signal"]["url"] = json!("https://x.com.invalid/thsottiaux/status/42");
    assert!(parse::codex(&raw, now).unwrap()["officialSignal"]["url"].is_null());
    raw["last_reset_at"] = json!(STAMP);
    assert!(parse::codex(&raw, now).unwrap()["officialSignal"].is_null());
    assert!(parse::codex(&raw, now - 61.0).is_none());
}

#[test]
fn gemini_requires_a_published_announcement_bound_to_its_post() {
    let now = parse::timestamp(STAMP).unwrap();
    let post = json!({"id":"125", "kind":"reset", "announced":true,"verification":"provisional",
        "scope":"all paid tiers","announced_at":STAMP,"text":"<text>",
        "source":{"type":"x_post","author":"gemini","url":"https://x.com/gemini/status/125"}});
    let mut raw =
        json!({"data":{"checked_at":STAMP,"forecast":{"probability":100},"latest_reset":post}});
    let value = parse::gemini(&raw, now).unwrap();
    assert!(value.get("forecast").is_none());
    assert_eq!(value["announcement"]["scope"], "paid");
    assert_eq!(value["announcement"]["text"], "<text>");
    assert_eq!(value["announcement"]["provisional"], true);
    for (key, invalid) in [
        ("id", json!("126")),
        ("announced", json!(false)),
        ("verification", json!("prediction")),
        ("announced_at", json!("2027-01-01T00:00:00Z")),
    ] {
        let mut other = raw.clone();
        other["data"]["latest_reset"][key] = invalid;
        assert!(parse::gemini(&other, now).is_none());
    }
    raw["data"]["latest_reset"] = Value::Null;
    assert!(parse::gemini(&raw, now).unwrap()["announcement"].is_null());
    raw["data"].as_object_mut().unwrap().remove("latest_reset");
    assert!(parse::gemini(&raw, now).is_none());
}

#[test]
fn requests_are_coalesced_and_failures_keep_only_stale_results() {
    let mut state = Cache::new(Source::Codex);
    let now = parse::timestamp(STAMP).unwrap();
    let ready = json!({"state":"ready","updatedAt":now,"lastResetAt":now-2.0,"officialSignal":{"endsAt":now+10.0}});
    assert!(state.begin(Check::Open, now));
    assert!(!state.begin(Check::Refresh, now + 61.0));
    state.finish(Some(ready.clone()), 0.0, now + 1.0);
    assert!(state.snapshot(now + 10.0)["officialSignal"].is_null());
    assert!(!state.begin(Check::Refresh, now + 59.0));
    assert!(!state.begin(Check::Open, now + 60.0));
    assert!(state.begin(Check::Refresh, now + 60.0));
    let retry = retry_at(Some("7200"), now + 61.0);
    state.finish(Some(ready), retry, now + 61.0);
    assert_eq!(state.snapshot(now + 62.0)["refresh"]["changed"], false);
    assert!(!state.begin(Check::Refresh, now + 7200.0));
    assert!(state.begin(Check::Open, retry));
    state.finish(None, 0.0, retry + 1.0);
    let status = state.snapshot(retry + 1.0);
    assert_eq!(status["stale"], true);
    assert_eq!(status["lastResetAt"], now - 2.0);
    assert_eq!(status["refresh"]["id"], 3);
    assert_eq!(retry_at(Some("1"), now), now + INTERVAL);
    assert_eq!(
        retry_at(Some("Wed, 28 Oct 2026 04:04:05 GMT"), now),
        now + 3600.0
    );
}
