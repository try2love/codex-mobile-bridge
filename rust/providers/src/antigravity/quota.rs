//! The older catalog reports one quota per model. Quota pools have their own
//! clock and require explicit native membership before attaching to a model.
use super::catalog::text;
use anyhow::{Context, Result, ensure};
use serde_json::{Value, json};
use time::{OffsetDateTime, format_description::well_known::Rfc3339};

fn credits(plan: &Value, key: &str) -> Option<u64> {
    match plan.get(key) {
        None => Some(0),
        Some(value) => value.as_u64().or_else(|| value.as_str()?.parse().ok()),
    }
}

pub(super) fn legacy(status: &Value, models: &[Value]) -> Option<Value> {
    let items: Vec<_> = models
        .iter()
        .filter(|m| m["quotaTag"].is_string())
        .map(|m| {
            json!({"name":m["name"],"val":m["quotaTag"],"status":m["quotaStatus"],
            "note":m["resetNote"].as_str().unwrap_or_default()})
        })
        .collect();
    let plan = &status["planStatus"];
    let line = if let (true, Some(prompt), Some(flow)) = (
        plan.is_object(),
        credits(plan, "availablePromptCredits"),
        credits(plan, "availableFlowCredits"),
    ) {
        format!("可用 Prompt 点数: {prompt} · Flow 点数: {flow}")
    } else {
        String::new()
    };
    if items.is_empty() && line.is_empty() {
        return None;
    }
    Some(
        json!({"tier":text(&status["userTier"]["name"]).unwrap_or_default(),"items":items,"credits":line}),
    )
}

fn window(bucket: &Value) -> Option<Value> {
    if !bucket.is_object() || !matches!(bucket.get("disabled"), None | Some(Value::Bool(false))) {
        return None;
    }
    let key = text(&bucket["window"])
        .unwrap_or("quota")
        .to_ascii_lowercase();
    let minutes = match key.as_str() {
        "5h" => Some(300),
        "daily" | "1d" => Some(1440),
        "weekly" | "7d" => Some(10080),
        _ => None,
    };
    let percent = bucket["remainingFraction"]
        .as_f64()
        .filter(|n| (0.0..=1.0).contains(n))
        .map(|n| (n * 1000.).round() / 10.);
    let reset = text(&bucket["resetTime"])
        .and_then(|raw| OffsetDateTime::parse(raw, &Rfc3339).ok())
        .map(|time| time.unix_timestamp());
    Some(
        json!({"id":text(&bucket["bucketId"]).unwrap_or(&key),"kind":key,
        "label":text(&bucket["displayName"]).unwrap_or_default(),"windowDurationMins":minutes,
        "remainingPercent":percent,"resetsAt":reset}),
    )
}

fn members(raw: &Value) -> Vec<&str> {
    const MARKER: &str = "models within this group:";
    let Some(description) = raw.as_str().filter(|s| s.len() <= 16384) else {
        return vec![];
    };
    let Some(start) = description.to_ascii_lowercase().find(MARKER) else {
        return vec![];
    };
    description[start + MARKER.len()..]
        .trim_start()
        .lines()
        .next()
        .unwrap_or_default()
        .split(',')
        .map(str::trim)
        .filter(|s| !s.is_empty() && s.len() <= 512 && !s.chars().any(char::is_control))
        .collect()
}

pub(super) fn groups(value: &Value) -> Result<Vec<Value>> {
    let source = value["response"]["groups"]
        .as_array()
        .context("原生额度分组无效")?;
    ensure!(source.len() <= 128);
    let mut groups = Vec::new();
    for group in source {
        let Some(buckets) = group["buckets"].as_array() else {
            continue;
        };
        ensure!(buckets.len() <= 32);
        let mut windows: Vec<_> = buckets.iter().filter_map(window).collect();
        if windows.is_empty() {
            continue;
        }
        windows.sort_by_key(|w| w["windowDurationMins"].as_u64().unwrap_or(u64::MAX));
        let models = members(&group["description"]);
        ensure!(models.len() <= 256);
        groups.push(
            json!({"name":text(&group["displayName"]).unwrap_or("Model Quota"),
            "models":models,"windows":windows}),
        );
    }
    Ok(groups)
}

pub(super) fn overlay(catalog: &mut Value, groups: &[Value], checked: Option<i64>, state: &str) {
    use std::collections::HashMap;
    if groups.is_empty() && !catalog["usageSummary"].is_object() {
        return;
    }
    let mut membership = HashMap::new();
    for (index, group) in groups.iter().enumerate() {
        let names = group["models"]
            .as_array()
            .into_iter()
            .flatten()
            .chain([&group["name"]]);
        for name in names.filter_map(text) {
            let entry = membership
                .entry(name.trim().to_lowercase())
                .or_insert(Some(index));
            if *entry != Some(index) {
                *entry = None;
            }
        }
    }
    for model in catalog["models"].as_array_mut().into_iter().flatten() {
        let hits = [&model["id"], &model["name"]]
            .into_iter()
            .filter_map(text)
            .filter_map(|name| membership.get(&name.trim().to_lowercase()).copied())
            .reduce(|first, next| if first == next { first } else { None });
        if let Some(Some(index)) = hits {
            model["quotaWindows"] = groups[index]["windows"].clone();
        }
    }
    let summary = &mut catalog["usageSummary"];
    summary["status"] = json!(state);
    if let Some(time) = checked {
        summary["checkedAt"] = json!(time);
    }
    if !groups.is_empty() {
        summary["groups"] = json!(groups);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn quota_windows_require_unambiguous_membership_and_real_measurements() -> Result<()> {
        let response = json!({"response":{"groups":[
            {"displayName":"Pool", "description":"Models within this group: Model-A, duplicated",
             "buckets":[{"window":"weekly","remainingFraction":false},
                {"window":"5h","remainingFraction":0,"resetTime":"2026-01-01T00:00:00Z"},
                {"window":"merely a label","disabled":true}]},
            {"displayName":"Other", "description":"models within this group: duplicated",
             "buckets":[{"window":"1d","remainingFraction":1.2}]}]}});
        let groups = groups(&response)?;
        let mut catalog = json!({"models":[{"id":"model-a"},{"id":"DUPLICATED"},
            {"id":"Model-A-Pro"},{"id":"Other","name":"Model-A"}]});
        overlay(&mut catalog, &groups, Some(2), "stale");
        let windows = &catalog["models"][0]["quotaWindows"];
        assert_eq!(windows.as_array().unwrap().len(), 2);
        assert_eq!(windows[0]["remainingPercent"], 0.0);
        assert_eq!(windows[0]["resetsAt"], 1767225600);
        assert!(windows[1]["remainingPercent"].is_null());
        assert!(groups[1]["windows"][0]["remainingPercent"].is_null());
        assert_eq!(catalog["usageSummary"]["status"], "stale");
        for index in 1..=3 {
            assert!(catalog["models"][index].get("quotaWindows").is_none());
        }
        assert!(legacy(&json!({}), &[]).is_none());
        assert!(legacy(&json!({"planStatus":{"availablePromptCredits":false}}), &[]).is_none());
        assert!(
            legacy(&json!({"planStatus":{}}), &[]).unwrap()["credits"]
                .as_str()
                .unwrap()
                .contains('0')
        );
        Ok(())
    }
}
