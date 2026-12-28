//! Only the native catalog can declare a model or an effort. Grouping is
//! presentation only, including for Orchestrator rows.
use anyhow::{Context, Result, ensure};
use bridge_domain::AntigravityModel;
use serde_json::{Value, json};
use sha2::{Digest, Sha256};
use std::{
    collections::{BTreeMap, BTreeSet},
    time::{SystemTime, UNIX_EPOCH},
};

const EFFORTS: [&str; 8] = [
    "none", "minimal", "low", "medium", "high", "xhigh", "max", "ultra",
];

pub(super) fn text(value: &Value) -> Option<&str> {
    value
        .as_str()
        .filter(|s| !s.trim().is_empty() && s.len() <= 512 && !s.chars().any(char::is_control))
}

struct Model<'a> {
    id: &'a str,
    label: &'a str,
    native: &'a str,
    quota: &'a Value,
}

impl<'a> Model<'a> {
    fn parse(row: &'a Value) -> Option<Self> {
        let id = text(&row["modelId"])?;
        if !matches!(row.get("disabled"), None | Some(Value::Bool(false)))
            || row["tagTitle"] == "Unavailable"
            || id.ends_with("-disabled")
        {
            return None;
        }
        Some(Self {
            id,
            label: text(&row["label"]).unwrap_or(id),
            native: text(&row["modelOrAlias"]["model"])?,
            quota: &row["quotaInfo"],
        })
    }

    fn variant(&self) -> Option<(String, &'a str, &'static str)> {
        let (name, suffix) = self.label.trim().strip_suffix(')')?.rsplit_once('(')?;
        let effort = EFFORTS
            .into_iter()
            .find(|e| e.eq_ignore_ascii_case(suffix))?;
        let name = name.trim();
        if name.is_empty() {
            return None;
        }
        let base = match self.id.rsplit_once(['-', '_']) {
            Some((base, tail)) if !base.is_empty() && tail.eq_ignore_ascii_case(effort) => {
                base.to_string()
            }
            _ => name
                .to_ascii_lowercase()
                .split(|c: char| !c.is_ascii_alphanumeric() && c != '.')
                .filter(|s| !s.is_empty())
                .collect::<Vec<_>>()
                .join("-"),
        };
        (!base.is_empty()).then_some((base, name, effort))
    }

    fn fraction(&self) -> Option<f64> {
        let quota = self.quota.as_object()?;
        match quota.get("remainingFraction") {
            Some(number) => number.as_f64().filter(|n| (0.0..=1.0).contains(n)),
            None => Some(0.0),
        }
    }
}

fn quota(row: &mut Value, models: &[&Model<'_>]) {
    let Some((fraction, model)) = models
        .iter()
        .filter_map(|m| Some((m.fraction()?, m)))
        .min_by(|a, b| a.0.total_cmp(&b.0))
    else {
        return;
    };
    let (label, status) = if fraction == 0. {
        ("已用尽".into(), "exhausted")
    } else if fraction >= 0.999 {
        ("剩余 100%".into(), "good")
    } else {
        let status = if fraction <= 0.005 {
            "exhausted"
        } else if fraction < 0.2 {
            "warning"
        } else {
            "good"
        };
        (format!("剩余 {:.1}%", fraction * 100.), status)
    };
    row["quotaTag"] = json!(label);
    row["quotaStatus"] = json!(status);
    if fraction < 0.999
        && let Some(reset) = text(&model.quota["resetTime"])
    {
        row["resetNote"] = json!(format!("重置时间 {reset}"));
    }
}

fn rows(data: &Value) -> Result<Vec<Value>> {
    let configs = data["clientModelConfigs"]
        .as_array()
        .context("原生模型目录缺失")?;
    ensure!(configs.len() <= 2048, "原生模型目录过大");
    let mut enabled: BTreeMap<&str, BTreeSet<&str>> = BTreeMap::new();
    let mut models = configs.iter().filter_map(Model::parse).collect::<Vec<_>>();
    for model in &models {
        enabled.entry(model.id).or_default().insert(model.native);
    }
    let mut seen = BTreeSet::new();
    models.retain(|model| {
        let r = &data["deprecatedModelReplacements"][model.id];
        if let (Some(next), Some(native)) = (text(&r["newModelId"]), text(&r["newModelEnum"]))
            && next != model.id
            && r["oldModelEnum"] == model.native
            && enabled
                .get(next)
                .is_some_and(|ids| ids.len() == 1 && ids.contains(native))
        {
            return false;
        }
        enabled[model.id].len() == 1 && seen.insert(model.id)
    });
    // A base may collide with a flat model, or two native IDs can share an
    // effort. In either case keep all members individually addressable.
    let mut flat = BTreeSet::new();
    let mut variants = BTreeMap::<String, BTreeMap<&str, &Model<'_>>>::new();
    for model in &models {
        if let Some((base, _, effort)) = model.variant() {
            if variants
                .entry(base.clone())
                .or_default()
                .insert(effort, model)
                .is_some()
            {
                flat.insert(base);
            }
        } else {
            flat.insert(model.id.to_string());
        }
    }
    let default = text(&data["defaultOverrideModelConfig"]["modelOrAlias"]["model"]);
    let mut output = Vec::new();
    for model in &models {
        let mut row;
        if let Some((base, name, _)) = model.variant().filter(|(id, _, _)| !flat.contains(id)) {
            let Some(group) = variants.remove(&base) else {
                continue;
            };
            let efforts = EFFORTS
                .into_iter()
                .filter(|e| group.contains_key(e))
                .collect::<Vec<_>>();
            let declared = text(&data["groupedModels"][&base]["defaultThinkingSuffix"]);
            let selected = efforts
                .iter()
                .copied()
                .find(|e| Some(group[e].native) == default)
                .or_else(|| declared.filter(|e| group.contains_key(e)))
                .or_else(|| group.contains_key("medium").then_some("medium"))
                .unwrap_or(efforts[0]);
            row = json!({"id":base,"name":name,"efforts":efforts,"supportsEffort":true,"defaultEffort":selected,"nativeModel":group[selected].native,"variants":{}});
            for (effort, member) in &group {
                row["variants"][effort] =
                    json!({"id":member.id,"nativeModel":member.native,"label":member.label});
            }
            quota(&mut row, &group.values().copied().collect::<Vec<_>>());
        } else {
            row = json!({"id":model.id,"name":model.label,"efforts":[],"supportsEffort":false,"nativeModel":model.native});
            quota(&mut row, &[model]);
        }
        let name = row["name"].as_str().unwrap();
        let planner = name
            .strip_suffix(')')
            .and_then(|s| s.split_once('('))
            .filter(|(prefix, _)| prefix.trim().eq_ignore_ascii_case("Orchestrator"));
        if planner.is_some() || model.id.to_ascii_lowercase().contains("orchestrator") {
            row["plannerName"] = json!(planner.map_or(name, |(_, label)| label.trim()));
            row["orchestrator"] = json!(true);
        }
        if default.is_some_and(|d| d == row["nativeModel"]) {
            row["isDefault"] = json!(true);
        }
        output.push(row);
    }
    Ok(output)
}

pub(super) fn resolve(
    catalog: &Value,
    account: &str,
    model: &str,
    effort: &str,
) -> Result<AntigravityModel> {
    ensure!(
        catalog["cache"]["identity"] == account,
        "模型目录账号已变化"
    );
    let mut matches = catalog["models"]
        .as_array()
        .context("模型目录缺失")?
        .iter()
        .filter(|row| row["id"] == model);
    let row = matches.next().context("原生模型已不可用")?;
    ensure!(matches.next().is_none(), "原生模型不唯一");
    let native = if row["supportsEffort"] == true {
        ensure!(EFFORTS.contains(&effort), "请选择原生思考强度");
        &row["variants"][effort]["nativeModel"]
    } else {
        ensure!(effort.is_empty(), "此模型不支持思考强度");
        &row["nativeModel"]
    };
    Ok(AntigravityModel {
        model: model.into(),
        effort: effort.into(),
        native: text(native).context("模型或思考强度已不可用")?.into(),
    })
}

pub(super) fn account_identity(status: &Value, surface: &str, directory: &str) -> Result<String> {
    let account = text(&status["email"])
        .or_else(|| text(&status["userId"]))
        .context("原生账号不可用")?;
    Ok(hex::encode(Sha256::digest(serde_json::to_vec(&(
        "antigravity",
        directory,
        surface,
        account,
    ))?)))
}

pub(super) fn project(status: &Value, surface: &str, directory: &str) -> Result<Value> {
    let identity = account_identity(status, surface, directory)?;
    let models = rows(&status["cascadeModelConfigData"])?;
    let effort = models.iter().any(|row| row["supportsEffort"] == true);
    let updated = SystemTime::now().duration_since(UNIX_EPOCH)?.as_secs_f64();
    let notice = if models.is_empty() {
        "原客户端暂未提供可用模型列表"
    } else {
        ""
    };
    let summary = super::quota::legacy(status, &models);
    let mut catalog = json!({"models":models,"notice":notice,"cache":{"identity":identity,"updatedAt":updated,"surface":surface,"state":"fresh"},
        "capabilities":{"models":true,"manualModels":false,"manualEffort":false,"effort":effort}});
    if let Some(summary) = summary {
        catalog["usageSummary"] = summary;
    }
    Ok(catalog)
}

#[cfg(test)]
mod tests {
    use super::*;
    fn model(id: &str, name: &str, native: &str) -> Value {
        json!({"modelId":id,"label":name,"modelOrAlias":{"model":native},"private":"hidden"})
    }

    #[test]
    fn variants_keep_native_authority_and_account_scope() -> Result<()> {
        let mut low = model("v-low", "Gem (low)", "MODEL_L");
        low["quotaInfo"] = json!({});
        let status = json!({"email":"hidden@example.invalid","cascadeModelConfigData":{
            "clientModelConfigs":[model("v-high","Gem (High)","MODEL_H"),low,model("legacy","Orchestrator (Light)","MODEL_S"),model("flat-disabled","Flat","MODEL_F")],
            "groupedModels":{"v":{"defaultThinkingSuffix":"high"}},
            "deprecatedModelReplacements":{"legacy":{"oldModelEnum":"MODEL_S","newModelId":"v-low","newModelEnum":"MODEL_OTHER"}}
        }});
        let value = project(&status, "app", "source")?;
        assert!(!value.to_string().contains("hidden"));
        let rows = &value["models"];
        assert_eq!(rows.as_array().unwrap().len(), 2);
        assert_eq!(rows[0]["nativeModel"], "MODEL_H");
        assert_eq!(rows[0]["efforts"], json!(["low", "high"]));
        assert_eq!(rows[0]["quotaStatus"], "exhausted");
        assert_eq!(rows[1]["plannerName"], "Light");
        let account = value["cache"]["identity"].as_str().unwrap();
        let base = rows[0]["id"].as_str().unwrap();
        assert_eq!(resolve(&value, account, base, "low")?.native, "MODEL_L");
        assert_eq!(resolve(&value, account, "legacy", "")?.native, "MODEL_S");
        for (model, effort) in [
            (base, ""),
            (base, "max"),
            ("legacy", "low"),
            ("flat-disabled", ""),
            ("MODEL_H", ""),
        ] {
            assert!(resolve(&value, account, model, effort).is_err());
        }
        assert!(resolve(&value, "other", base, "high").is_err());
        assert_ne!(
            value["cache"]["identity"],
            project(&status, "cli", "source")?["cache"]["identity"]
        );
        assert!(project(&json!({}), "app", "source").is_err());
        Ok(())
    }

    #[test]
    fn preserves_distinct_native_ids_on_label_collision_and_checks_replacements() -> Result<()> {
        let data = json!({"clientModelConfigs":[model("a","Gem (High)","MODEL_A"),model("b","Gem (High)","MODEL_B"),model("old","Other","MODEL_O")],
            "deprecatedModelReplacements":{"old":{"oldModelEnum":"MODEL_O","newModelId":"b","newModelEnum":"MODEL_B"}}});
        let result = rows(&data)?;
        assert_eq!(result.len(), 2);
        assert_eq!(result[0]["id"], "a");
        assert_eq!(result[1]["id"], "b");
        assert_eq!(result[0]["supportsEffort"], false);
        Ok(())
    }
}
