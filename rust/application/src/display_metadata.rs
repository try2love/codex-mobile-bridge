use crate::{
    codec::{JsonSaver, JsonValue, default_private_json_saver, read_json_object_or_empty},
    organization::{
        OrganizationChoice, OrganizationKind, OrganizationMutation, OrganizationNotSent,
        validate_change,
    },
};
use anyhow::{Result, bail, ensure};
use std::{
    collections::BTreeMap,
    path::{Path, PathBuf},
    sync::Mutex,
    time::{Duration, Instant},
};
use uuid::Uuid;

#[derive(Clone, Debug, Eq, PartialEq)]
pub struct DisplayGroupItem {
    pub id: String,
    pub title: String,
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub struct DisplaySnapshot {
    pub project_id: Option<String>,
    pub section_id: Option<String>,
    pub projects: Vec<DisplayGroupItem>,
    pub sections: Vec<DisplayGroupItem>,
    pub title: Option<String>,
    pub scope: String,
    pub section_scope: String,
    pub status: String,
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub enum DisplayChangeKind {
    Rename {
        title: String,
    },
    CreateProject {
        title: String,
    },
    CreateSection {
        title: String,
    },
    Assign {
        kind: OrganizationKind,
        target_id: Option<String>,
        expected_id: Option<String>,
    },
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub struct DisplayChange {
    pub id: String,
    pub action: DisplayChangeKind,
}

#[derive(Clone, Debug, Default, Eq, PartialEq)]
pub struct SessionDisplayRow {
    pub id: String,
    pub title: Option<String>,
    pub native_title: Option<String>,
    pub rename_scope: Option<String>,
    pub supports_native_rename: bool,
    pub project_id: Option<String>,
    pub project_name: Option<String>,
    pub project_scope: Option<String>,
    pub section_id: Option<String>,
    pub section_name: Option<String>,
    pub section_scope: Option<String>,
    pub extra: BTreeMap<String, String>,
}

/// Allow an accepted native metadata write to become visible, never replaying it (`display_metadata.py::confirm_native_title`).
pub fn confirm_native_title<I: Eq + Clone>(
    mut read: impl FnMut() -> Result<Option<(I, String)>>,
    expected_identity: &I,
    expected_title: &str,
    mut sleep: impl FnMut(Duration),
) -> Result<(I, String)> {
    let deadline = Instant::now() + Duration::from_secs(2);
    let mut delay = Duration::from_millis(50);
    loop {
        let after = read().ok().flatten();
        if let Some((identity, title)) = after {
            ensure!(&identity == expected_identity, "改名期间原会话身份已变化");
            if title == expected_title {
                return Ok((identity, title));
            }
        }
        let now = Instant::now();
        if now >= deadline {
            bail!("改名读回尚未确认");
        }
        let remaining = deadline.saturating_duration_since(now);
        sleep(delay.min(remaining));
        delay = (delay * 2).min(Duration::from_millis(250));
    }
}

/// Gateway-owned display metadata; never mutates native execution identity (`display_metadata.py::DisplayMetadata`).
pub struct DisplayMetadata {
    path: PathBuf,
    lock: Mutex<()>,
    save: JsonSaver,
}

impl DisplayMetadata {
    pub fn new(directory: impl AsRef<Path>) -> Self {
        Self::with_saver(directory, default_private_json_saver())
    }

    pub fn with_saver(directory: impl AsRef<Path>, save: JsonSaver) -> Self {
        Self {
            path: directory.as_ref().join("display-metadata.json"),
            lock: Mutex::new(()),
            save,
        }
    }

    pub fn path(&self) -> &Path {
        &self.path
    }

    fn read_data(&self) -> Result<BTreeMap<String, JsonValue>> {
        read_json_object_or_empty(&self.path, "会话显示设置无效")
    }

    fn build_snapshot(
        data: &BTreeMap<String, JsonValue>,
        scope: &str,
        sid: &str,
    ) -> DisplaySnapshot {
        let group = data.get(scope).and_then(JsonValue::as_object);
        let row = group
            .and_then(|g| g.get("sessions"))
            .and_then(JsonValue::as_object)
            .and_then(|s| s.get(sid))
            .and_then(JsonValue::as_object);
        let parse_items = |field: &str| -> Vec<DisplayGroupItem> {
            group
                .and_then(|g| g.get(field))
                .and_then(JsonValue::as_array)
                .map(|arr| {
                    arr.iter()
                        .filter_map(JsonValue::as_object)
                        .filter_map(|item| {
                            Some(DisplayGroupItem {
                                id: item.get("id")?.as_str()?.to_owned(),
                                title: item.get("title")?.as_str()?.to_owned(),
                            })
                        })
                        .collect()
                })
                .unwrap_or_default()
        };
        DisplaySnapshot {
            project_id: row
                .and_then(|r| r.get("projectId"))
                .and_then(JsonValue::as_str)
                .map(str::to_owned),
            section_id: row
                .and_then(|r| r.get("sectionId"))
                .and_then(JsonValue::as_str)
                .map(str::to_owned),
            title: row
                .and_then(|r| r.get("title"))
                .and_then(JsonValue::as_str)
                .map(str::to_owned),
            projects: parse_items("projects"),
            sections: parse_items("sections"),
            scope: "bridge".into(),
            section_scope: "bridge".into(),
            status: "confirmed".into(),
        }
    }

    pub fn snapshot(&self, scope: &str, sid: &str) -> Result<DisplaySnapshot> {
        let _guard = self.lock.lock().unwrap();
        let data = self.read_data()?;
        Ok(Self::build_snapshot(&data, scope, sid))
    }

    pub fn clear_alias(&self, scope: &str, sid: &str) -> Result<()> {
        let _guard = self.lock.lock().unwrap();
        let mut data = self.read_data()?;
        let removed = data
            .get_mut(scope)
            .and_then(JsonValue::as_object_mut)
            .and_then(|g| g.get_mut("sessions"))
            .and_then(JsonValue::as_object_mut)
            .and_then(|s| s.get_mut(sid))
            .and_then(JsonValue::as_object_mut)
            .and_then(|row| row.remove("title"))
            .is_some();
        if removed {
            (self.save)(&self.path, &JsonValue::Object(data))?;
        }
        Ok(())
    }

    pub fn decorate(&self, scope: &str, row: &SessionDisplayRow) -> Result<SessionDisplayRow> {
        let mut result = row.clone();
        self.decorate_batch([(scope, &mut result)])?;
        Ok(result)
    }

    /// One consistent read for a mixed list, with a separate scope per entry.
    pub fn decorate_batch<'a>(
        &self,
        rows: impl IntoIterator<Item = (&'a str, &'a mut SessionDisplayRow)>,
    ) -> Result<()> {
        let _guard = self.lock.lock().unwrap();
        let data = self.read_data()?;
        for (scope, row) in rows {
            Self::apply(&data, scope, row);
        }
        Ok(())
    }

    fn apply(data: &BTreeMap<String, JsonValue>, scope: &str, result: &mut SessionDisplayRow) {
        let Some(group) = data.get(scope).and_then(JsonValue::as_object) else {
            return;
        };
        let Some(saved) = group
            .get("sessions")
            .and_then(JsonValue::as_object)
            .and_then(|s| s.get(&result.id))
            .and_then(JsonValue::as_object)
        else {
            return;
        };

        if let Some(alias) = saved.get("title").and_then(JsonValue::as_str)
            && !alias.is_empty()
            && !result.supports_native_rename
        {
            result.native_title = result.title.clone();
            result.title = Some(alias.to_owned());
            result.rename_scope = Some("bridge".into());
        }

        if let Some(project_val) = saved.get("projectId") {
            let identifier = project_val.as_str().map(str::to_owned);
            let name = identifier.as_deref().and_then(|id| {
                group
                    .get("projects")
                    .and_then(JsonValue::as_array)
                    .and_then(|items| {
                        items.iter().find_map(|item| {
                            let obj = item.as_object()?;
                            (obj.get("id")?.as_str()? == id)
                                .then(|| obj.get("title")?.as_str().map(str::to_owned))
                                .flatten()
                        })
                    })
            });
            result.project_id = identifier;
            result.project_name = name;
            result.project_scope = Some("bridge".into());
        }

        if let Some(section_val) = saved.get("sectionId") {
            let identifier = section_val.as_str().map(str::to_owned);
            let name = identifier.as_deref().and_then(|id| {
                group
                    .get("sections")
                    .and_then(JsonValue::as_array)
                    .and_then(|items| {
                        items.iter().find_map(|item| {
                            let obj = item.as_object()?;
                            (obj.get("id")?.as_str()? == id)
                                .then(|| obj.get("title")?.as_str().map(str::to_owned))
                                .flatten()
                        })
                    })
            });
            result.section_id = identifier;
            result.section_name = name;
            result.section_scope = Some("bridge".into());
        }
    }

    pub fn change(
        &self,
        scope: &str,
        sid: &str,
        change: &DisplayChange,
    ) -> Result<DisplaySnapshot> {
        Uuid::parse_str(&change.id).map_err(|_| anyhow::anyhow!("会话显示设置无效"))?;
        match &change.action {
            DisplayChangeKind::Rename { title }
            | DisplayChangeKind::CreateProject { title }
            | DisplayChangeKind::CreateSection { title } => {
                let trimmed = title.trim();
                ensure!(
                    !trimmed.is_empty() && trimmed.chars().count() <= 120,
                    "请输入 1–120 字的名称"
                );
            }
            DisplayChangeKind::Assign { .. } => {}
        }

        let receipt_payload = encode_display_receipt(sid, change);
        let _guard = self.lock.lock().unwrap();
        let mut data = self.read_data()?;

        {
            let existing_receipt = data
                .get(scope)
                .and_then(JsonValue::as_object)
                .and_then(|g| g.get("requests"))
                .and_then(JsonValue::as_object)
                .and_then(|r| r.get(&change.id));
            if let Some(old) = existing_receipt {
                ensure!(old == &receipt_payload, "相同请求标识不能用于不同操作");
                return Ok(Self::build_snapshot(&data, scope, sid));
            }
        }

        let current_snapshot = Self::build_snapshot(&data, scope, sid);
        let group = data
            .entry(scope.to_owned())
            .or_insert_with(|| JsonValue::Object(BTreeMap::new()))
            .as_object_mut()
            .ok_or_else(|| anyhow::anyhow!("会话显示设置无效"))?;

        match &change.action {
            DisplayChangeKind::Rename { title } => {
                let row = ensure_session_row(group, sid)?;
                row.insert("title".into(), JsonValue::Str(title.trim().to_owned()));
            }
            DisplayChangeKind::CreateProject { title } => {
                let target_id = ensure_group_choice(group, "projects", title.trim())?;
                let row = ensure_session_row(group, sid)?;
                row.insert("projectId".into(), JsonValue::Str(target_id));
            }
            DisplayChangeKind::CreateSection { title } => {
                let target_id = ensure_group_choice(group, "sections", title.trim())?;
                let row = ensure_session_row(group, sid)?;
                row.insert("sectionId".into(), JsonValue::Str(target_id));
            }
            DisplayChangeKind::Assign {
                kind,
                target_id,
                expected_id,
            } => {
                let projects: Vec<OrganizationChoice> = current_snapshot
                    .projects
                    .iter()
                    .map(|p| OrganizationChoice {
                        id: p.id.clone(),
                        name: p.title.clone(),
                    })
                    .collect();
                let sections: Vec<OrganizationChoice> = current_snapshot
                    .sections
                    .iter()
                    .map(|s| OrganizationChoice {
                        id: s.id.clone(),
                        name: s.title.clone(),
                    })
                    .collect();
                validate_change(
                    &projects,
                    &sections,
                    current_snapshot.project_id.as_deref(),
                    current_snapshot.section_id.as_deref(),
                    &OrganizationMutation {
                        kind: *kind,
                        target_id: target_id.clone(),
                        expected_id: expected_id.clone(),
                    },
                )?;
                let field = match kind {
                    OrganizationKind::Project => "projectId",
                    OrganizationKind::Section => "sectionId",
                };
                let row = ensure_session_row(group, sid)?;
                row.insert(
                    field.into(),
                    match target_id {
                        Some(id) => JsonValue::Str(id.clone()),
                        None => JsonValue::Null,
                    },
                );
            }
        }

        let requests = group
            .entry("requests".into())
            .or_insert_with(|| JsonValue::Object(BTreeMap::new()))
            .as_object_mut()
            .ok_or_else(|| anyhow::anyhow!("会话显示设置无效"))?;
        requests.insert(change.id.clone(), receipt_payload);

        (self.save)(&self.path, &JsonValue::Object(data.clone()))?;
        Ok(Self::build_snapshot(&data, scope, sid))
    }
}

fn ensure_session_row<'a>(
    group: &'a mut BTreeMap<String, JsonValue>,
    sid: &str,
) -> Result<&'a mut BTreeMap<String, JsonValue>> {
    let sessions = group
        .entry("sessions".into())
        .or_insert_with(|| JsonValue::Object(BTreeMap::new()))
        .as_object_mut()
        .ok_or_else(|| anyhow::anyhow!("会话显示设置无效"))?;
    sessions
        .entry(sid.to_owned())
        .or_insert_with(|| JsonValue::Object(BTreeMap::new()))
        .as_object_mut()
        .ok_or_else(|| anyhow::anyhow!("会话显示设置无效"))
}

fn ensure_group_choice(
    group: &mut BTreeMap<String, JsonValue>,
    field: &str,
    trimmed_title: &str,
) -> Result<String> {
    let entry = group
        .entry(field.to_owned())
        .or_insert_with(|| JsonValue::Array(Vec::new()));
    let JsonValue::Array(choices) = entry else {
        bail!("会话显示设置无效");
    };
    if let Some(existing) = choices.iter().find_map(|item| {
        let obj = item.as_object()?;
        (obj.get("title")?.as_str()? == trimmed_title)
            .then(|| obj.get("id")?.as_str().map(str::to_owned))
            .flatten()
    }) {
        return Ok(existing);
    }
    let id = Uuid::new_v4().to_string();
    let mut item = BTreeMap::new();
    item.insert("id".into(), JsonValue::Str(id.clone()));
    item.insert("title".into(), JsonValue::Str(trimmed_title.to_owned()));
    choices.push(JsonValue::Object(item));
    Ok(id)
}

fn encode_display_receipt(sid: &str, change: &DisplayChange) -> JsonValue {
    let mut change_map = BTreeMap::new();
    change_map.insert("id".into(), JsonValue::Str(change.id.clone()));
    match &change.action {
        DisplayChangeKind::Rename { title } => {
            change_map.insert("kind".into(), JsonValue::Str("rename".into()));
            change_map.insert("title".into(), JsonValue::Str(title.clone()));
        }
        DisplayChangeKind::CreateProject { title } => {
            change_map.insert("kind".into(), JsonValue::Str("create-project".into()));
            change_map.insert("title".into(), JsonValue::Str(title.clone()));
        }
        DisplayChangeKind::CreateSection { title } => {
            change_map.insert("kind".into(), JsonValue::Str("create-section".into()));
            change_map.insert("title".into(), JsonValue::Str(title.clone()));
        }
        DisplayChangeKind::Assign {
            kind,
            target_id,
            expected_id,
        } => {
            change_map.insert("kind".into(), JsonValue::Str(kind.as_str().to_owned()));
            change_map.insert(
                "targetId".into(),
                match target_id {
                    Some(id) => JsonValue::Str(id.clone()),
                    None => JsonValue::Null,
                },
            );
            change_map.insert(
                "expectedId".into(),
                match expected_id {
                    Some(id) => JsonValue::Str(id.clone()),
                    None => JsonValue::Null,
                },
            );
        }
    }
    let mut outer = BTreeMap::new();
    outer.insert("sid".into(), JsonValue::Str(sid.to_owned()));
    outer.insert("change".into(), JsonValue::Object(change_map));
    JsonValue::Object(outer)
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub struct NativeTitleObservation {
    pub identity: BTreeMap<String, Option<String>>,
    pub title: String,
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub enum NativeRenameDispatchOutcome {
    Sent,
    NotSent { message: Option<String> },
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub struct NativeRenameResult {
    pub identity: BTreeMap<String, Option<String>>,
    pub title: String,
    pub status: String,
    pub scope: String,
}

/// A pending native rename blocks new writes until native readback confirms it (`display_metadata.py::RenameCommands`).
pub struct RenameCommands {
    path: PathBuf,
    lock: Mutex<()>,
    save: JsonSaver,
}

impl RenameCommands {
    pub fn new(directory: impl AsRef<Path>) -> Self {
        Self::with_saver(directory, default_private_json_saver())
    }

    pub fn with_saver(directory: impl AsRef<Path>, save: JsonSaver) -> Self {
        Self {
            path: directory.as_ref().join("session-renames.json"),
            lock: Mutex::new(()),
            save,
        }
    }

    pub fn perform(
        &self,
        sid: &str,
        request_id: &str,
        raw_title: &str,
        read: impl FnMut() -> Result<Option<NativeTitleObservation>>,
        dispatch: impl FnOnce(&str) -> Result<NativeRenameDispatchOutcome>,
    ) -> Result<NativeRenameResult> {
        self.perform_with_sleep(
            sid,
            request_id,
            raw_title,
            read,
            dispatch,
            std::thread::sleep,
        )
    }

    pub fn perform_with_sleep(
        &self,
        sid: &str,
        request_id: &str,
        raw_title: &str,
        mut read: impl FnMut() -> Result<Option<NativeTitleObservation>>,
        dispatch: impl FnOnce(&str) -> Result<NativeRenameDispatchOutcome>,
        sleep: impl FnMut(Duration),
    ) -> Result<NativeRenameResult> {
        Uuid::parse_str(request_id).map_err(|_| anyhow::anyhow!("聊天改名请求无效"))?;
        let trimmed = raw_title.trim();
        ensure!(
            !trimmed.is_empty()
                && trimmed.chars().count() <= 120
                && !raw_title
                    .chars()
                    .any(|c| (c as u32) <= 0x1F || (c as u32) == 0x7F),
            "标题为 1–120 字，不能包含控制字符"
        );

        let _guard = self.lock.lock().unwrap();
        let mut entries = read_json_object_or_empty(&self.path, "聊天改名记录无效")?;
        if let Some(old) = entries.get(request_id).and_then(JsonValue::as_object)
            && (old.get("sid").and_then(JsonValue::as_str) != Some(sid)
                || old.get("title").and_then(JsonValue::as_str) != Some(trimmed))
        {
            bail!("相同请求标识不能用于不同操作");
        }

        let before = read()?.ok_or_else(|| anyhow::anyhow!("原会话状态暂时不可读，请稍后重试"))?;
        let before_identity_json = encode_identity_map(&before.identity);

        let mut reconciled = false;
        for entry_val in entries.values_mut() {
            let Some(entry) = entry_val.as_object_mut() else {
                continue;
            };
            if entry.get("sid").and_then(JsonValue::as_str) == Some(sid)
                && entry.get("status").and_then(JsonValue::as_str) == Some("unknown")
            {
                if entry.get("identity") != Some(&before_identity_json)
                    || entry.get("title").and_then(JsonValue::as_str) != Some(before.title.as_str())
                {
                    bail!("此前改名结果待核对；不会重复提交，请先在原客户端核对");
                }
                entry.insert("status".into(), JsonValue::Str("confirmed".into()));
                reconciled = true;
            }
        }

        if let Some(old_status) = entries
            .get(request_id)
            .and_then(JsonValue::as_object)
            .and_then(|o| o.get("status"))
            .and_then(JsonValue::as_str)
            .map(str::to_owned)
        {
            (self.save)(&self.path, &JsonValue::Object(entries))?;
            return Ok(NativeRenameResult {
                identity: before.identity,
                title: before.title,
                status: old_status,
                scope: "native".into(),
            });
        }

        let initial_status = if reconciled && before.title == trimmed {
            "confirmed"
        } else {
            "unknown"
        };
        let mut entry = BTreeMap::new();
        entry.insert("sid".into(), JsonValue::Str(sid.to_owned()));
        entry.insert("title".into(), JsonValue::Str(trimmed.to_owned()));
        entry.insert("identity".into(), before_identity_json);
        entry.insert("status".into(), JsonValue::Str(initial_status.into()));
        entries.insert(request_id.to_owned(), JsonValue::Object(entry));
        (self.save)(&self.path, &JsonValue::Object(entries.clone()))?;

        if initial_status == "confirmed" {
            return Ok(NativeRenameResult {
                identity: before.identity,
                title: before.title,
                status: "confirmed".into(),
                scope: "native".into(),
            });
        }

        let outcome = match dispatch(trimmed) {
            Ok(NativeRenameDispatchOutcome::NotSent { message }) => {
                entries.remove(request_id);
                (self.save)(&self.path, &JsonValue::Object(entries))?;
                return Err(OrganizationNotSent(
                    message.unwrap_or_else(|| "原会话状态已变化，请刷新后重试".into()),
                )
                .into());
            }
            Err(err) => {
                if err.downcast_ref::<OrganizationNotSent>().is_some() {
                    entries.remove(request_id);
                    (self.save)(&self.path, &JsonValue::Object(entries))?;
                    return Err(err);
                }
                bail!("改名结果待核对；不会重复提交，请先在原客户端核对");
            }
            Ok(NativeRenameDispatchOutcome::Sent) => confirm_native_title(
                || Ok(read()?.map(|obs| (obs.identity, obs.title))),
                &before.identity,
                trimmed,
                sleep,
            ),
        };

        let (after_identity, after_title) = match outcome {
            Ok(confirmed) => confirmed,
            Err(_) => bail!("改名结果待核对；不会重复提交，请先在原客户端核对"),
        };

        if let Some(obj) = entries
            .get_mut(request_id)
            .and_then(JsonValue::as_object_mut)
        {
            obj.insert("status".into(), JsonValue::Str("confirmed".into()));
        }
        (self.save)(&self.path, &JsonValue::Object(entries))?;
        Ok(NativeRenameResult {
            identity: after_identity,
            title: after_title,
            status: "confirmed".into(),
            scope: "native".into(),
        })
    }
}

fn encode_identity_map(identity: &BTreeMap<String, Option<String>>) -> JsonValue {
    let mut map = BTreeMap::new();
    for (key, value) in identity {
        map.insert(
            key.clone(),
            match value {
                Some(text) => JsonValue::Str(text.clone()),
                None => JsonValue::Null,
            },
        );
    }
    JsonValue::Object(map)
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::{cell::RefCell, fs};

    fn temp_dir() -> PathBuf {
        let dir = std::env::temp_dir().join(format!("cmb-display-{}", Uuid::new_v4()));
        fs::create_dir_all(&dir).unwrap();
        dir
    }

    fn identity_of(id: &str) -> BTreeMap<String, Option<String>> {
        BTreeMap::from([
            ("id".into(), Some(id.to_owned())),
            ("cwd".into(), Some("/original".into())),
        ])
    }

    #[test]
    fn persistent_project_section_and_alias_do_not_change_native_identity() -> Result<()> {
        let dir = temp_dir();
        let store = DisplayMetadata::new(&dir);
        let project = store.change(
            "one",
            "chat",
            &DisplayChange {
                id: Uuid::new_v4().to_string(),
                action: DisplayChangeKind::CreateProject {
                    title: "工程".into(),
                },
            },
        )?;
        let section = store.change(
            "one",
            "chat",
            &DisplayChange {
                id: Uuid::new_v4().to_string(),
                action: DisplayChangeKind::CreateSection {
                    title: "待办".into(),
                },
            },
        )?;
        store.change(
            "one",
            "chat",
            &DisplayChange {
                id: Uuid::new_v4().to_string(),
                action: DisplayChangeKind::Rename {
                    title: "显示名称".into(),
                },
            },
        )?;

        let original = SessionDisplayRow {
            id: "chat".into(),
            title: Some("Native".into()),
            extra: BTreeMap::from([
                ("cwd".into(), "/original".into()),
                ("owner".into(), "owner".into()),
                ("provider".into(), "upstream".into()),
            ]),
            ..SessionDisplayRow::default()
        };

        let decorated = DisplayMetadata::new(&dir).decorate("one", &original)?;
        assert_eq!(decorated.title.as_deref(), Some("显示名称"));
        assert_eq!(decorated.native_title.as_deref(), Some("Native"));
        assert_eq!(decorated.rename_scope.as_deref(), Some("bridge"));
        assert_eq!(decorated.project_id, project.project_id);
        assert_eq!(decorated.section_id, section.section_id);
        assert_eq!(decorated.project_name.as_deref(), Some("工程"));
        assert_eq!(decorated.section_name.as_deref(), Some("待办"));
        assert_eq!(decorated.extra, original.extra);
        assert_eq!(store.decorate("two", &original)?, original);

        // Verified native title is not masked, while stored alias remains until cleared
        let mut native_capable = original.clone();
        native_capable.title = Some("原生标题".into());
        native_capable.supports_native_rename = true;
        let native_decorated = store.decorate("one", &native_capable)?;
        assert_eq!(native_decorated.title.as_deref(), Some("原生标题"));
        assert_eq!(native_decorated.rename_scope, None);
        assert_eq!(
            store.snapshot("one", "chat")?.title.as_deref(),
            Some("显示名称")
        );

        store.clear_alias("one", "chat")?;
        assert_eq!(store.snapshot("one", "chat")?.title, None);

        let _ = fs::remove_dir_all(&dir);
        Ok(())
    }

    #[test]
    fn idempotent_create_conflict_and_stale_assignment() -> Result<()> {
        let dir = temp_dir();
        let store = DisplayMetadata::new(&dir);
        let body = DisplayChange {
            id: Uuid::new_v4().to_string(),
            action: DisplayChangeKind::CreateProject {
                title: "项目".into(),
            },
        };
        let first = store.change("one", "chat", &body)?;
        assert_eq!(store.change("one", "chat", &body)?, first);
        assert_eq!(store.snapshot("one", "chat")?.projects.len(), 1);

        assert!(store.change("one", "other", &body).is_err());
        assert!(
            store
                .change(
                    "one",
                    "chat",
                    &DisplayChange {
                        id: Uuid::new_v4().to_string(),
                        action: DisplayChangeKind::Assign {
                            kind: OrganizationKind::Project,
                            target_id: None,
                            expected_id: Some("stale".into()),
                        },
                    },
                )
                .is_err()
        );

        store.change(
            "one",
            "chat",
            &DisplayChange {
                id: Uuid::new_v4().to_string(),
                action: DisplayChangeKind::Assign {
                    kind: OrganizationKind::Project,
                    target_id: None,
                    expected_id: first.project_id.clone(),
                },
            },
        )?;
        assert_eq!(store.snapshot("one", "chat")?.project_id, None);
        let _ = fs::remove_dir_all(&dir);
        Ok(())
    }

    #[test]
    fn native_rename_unknown_blocks_new_request_reconciles_and_clears_not_sent() -> Result<()> {
        let dir = temp_dir();
        let commands = RenameCommands::new(&dir);
        let current_title = RefCell::new("old".to_owned());
        let req_id = Uuid::new_v4().to_string();
        let mut dispatches = 0usize;

        let err = commands
            .perform_with_sleep(
                "chat",
                &req_id,
                "new",
                || {
                    Ok(Some(NativeTitleObservation {
                        identity: identity_of("chat"),
                        title: current_title.borrow().clone(),
                    }))
                },
                |_| {
                    dispatches += 1;
                    bail!("timeout")
                },
                |_| {},
            )
            .unwrap_err();
        assert!(err.to_string().contains("待核对"));

        let err2 = RenameCommands::new(&dir)
            .perform_with_sleep(
                "chat",
                &Uuid::new_v4().to_string(),
                "new",
                || {
                    Ok(Some(NativeTitleObservation {
                        identity: identity_of("chat"),
                        title: current_title.borrow().clone(),
                    }))
                },
                |_| {
                    dispatches += 1;
                    Ok(NativeRenameDispatchOutcome::Sent)
                },
                |_| {},
            )
            .unwrap_err();
        assert!(err2.to_string().contains("待核对"));
        assert_eq!(dispatches, 1);

        // Once native readback reflects "new", retrying reconciles without dispatching
        *current_title.borrow_mut() = "new".into();
        let reconciled = RenameCommands::new(&dir).perform_with_sleep(
            "chat",
            &req_id,
            "new",
            || {
                Ok(Some(NativeTitleObservation {
                    identity: identity_of("chat"),
                    title: current_title.borrow().clone(),
                }))
            },
            |_| {
                dispatches += 1;
                Ok(NativeRenameDispatchOutcome::Sent)
            },
            |_| {},
        )?;
        assert_eq!(reconciled.status, "confirmed");
        assert_eq!(dispatches, 1);

        // Explicit NotSent removes intent and allows retry with same request id
        let retry_id = Uuid::new_v4().to_string();
        let err_not_sent = commands
            .perform_with_sleep(
                "chat",
                &retry_id,
                "next-title",
                || {
                    Ok(Some(NativeTitleObservation {
                        identity: identity_of("chat"),
                        title: current_title.borrow().clone(),
                    }))
                },
                |_| Ok(NativeRenameDispatchOutcome::NotSent { message: None }),
                |_| {},
            )
            .unwrap_err();
        assert!(err_not_sent.downcast_ref::<OrganizationNotSent>().is_some());

        let confirmed = commands.perform_with_sleep(
            "chat",
            &retry_id,
            "next-title",
            || {
                Ok(Some(NativeTitleObservation {
                    identity: identity_of("chat"),
                    title: current_title.borrow().clone(),
                }))
            },
            |title| {
                *current_title.borrow_mut() = title.to_owned();
                Ok(NativeRenameDispatchOutcome::Sent)
            },
            |_| {},
        )?;
        assert_eq!(confirmed.status, "confirmed");
        assert_eq!(confirmed.title, "next-title");

        let _ = fs::remove_dir_all(&dir);
        Ok(())
    }

    #[test]
    fn native_readback_converges_without_replay_and_stops_on_identity_change() -> Result<()> {
        let dir = temp_dir();
        let commands = RenameCommands::new(&dir);
        let mut sequence = vec![
            Some(NativeTitleObservation {
                identity: identity_of("chat"),
                title: "old".into(),
            }),
            None,
            Some(NativeTitleObservation {
                identity: identity_of("chat"),
                title: "old".into(),
            }),
            Some(NativeTitleObservation {
                identity: identity_of("chat"),
                title: "new".into(),
            }),
        ]
        .into_iter();
        let mut sleeps = 0usize;
        let mut dispatches = 0usize;
        let result = commands.perform_with_sleep(
            "chat",
            &Uuid::new_v4().to_string(),
            "new",
            || Ok(sequence.next().flatten()),
            |_| {
                dispatches += 1;
                Ok(NativeRenameDispatchOutcome::Sent)
            },
            |_| sleeps += 1,
        )?;
        assert_eq!(result.title, "new");
        assert_eq!(dispatches, 1);
        assert_eq!(sleeps, 2);

        // Identity change aborts readback immediately without sleeping
        let mut changed_seq = vec![
            Some(NativeTitleObservation {
                identity: identity_of("chat"),
                title: "old".into(),
            }),
            Some(NativeTitleObservation {
                identity: identity_of("another"),
                title: "new".into(),
            }),
        ]
        .into_iter();
        let mut changed_sleeps = 0usize;
        let err = commands
            .perform_with_sleep(
                "other-chat",
                &Uuid::new_v4().to_string(),
                "new",
                || Ok(changed_seq.next().flatten()),
                |_| Ok(NativeRenameDispatchOutcome::Sent),
                |_| changed_sleeps += 1,
            )
            .unwrap_err();
        assert!(err.to_string().contains("待核对"));
        assert_eq!(changed_sleeps, 0);

        let _ = fs::remove_dir_all(&dir);
        Ok(())
    }
}
