use crate::{
    codec::{JsonSaver, JsonValue, default_private_json_saver, read_json_object_or_empty},
    identity::same_rpc_cwd,
};
use anyhow::{Result, bail, ensure};
use std::{
    collections::{BTreeMap, BTreeSet},
    fmt,
    path::{Path, PathBuf},
    sync::Mutex,
};
use uuid::Uuid;

#[derive(Clone, Debug, Eq, PartialEq)]
pub struct OrganizationNotSent(pub String);

impl fmt::Display for OrganizationNotSent {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.0)
    }
}

impl std::error::Error for OrganizationNotSent {}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum OrganizationKind {
    Project,
    Section,
}

impl OrganizationKind {
    pub fn parse(raw: &str) -> Option<Self> {
        match raw {
            "project" => Some(Self::Project),
            "section" => Some(Self::Section),
            _ => None,
        }
    }

    pub fn as_str(&self) -> &'static str {
        match self {
            Self::Project => "project",
            Self::Section => "section",
        }
    }
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub struct OrganizationChoice {
    pub id: String,
    pub name: String,
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub struct OrganizationMutation {
    pub kind: OrganizationKind,
    pub target_id: Option<String>,
    pub expected_id: Option<String>,
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub struct OrganizationCommandInput {
    pub id: String,
    pub mutation: OrganizationMutation,
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub struct ThreadExecutionIdentity {
    pub id: String,
    pub cwd: Option<String>,
    pub model_provider: Option<String>,
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub struct OrganizationSnapshot {
    pub id: String,
    pub project_id: Option<String>,
    pub section_id: Option<String>,
    pub identity: ThreadExecutionIdentity,
    pub projects: Vec<OrganizationChoice>,
    pub sections: Vec<OrganizationChoice>,
    pub status: String,
}

impl OrganizationSnapshot {
    pub fn current_id(&self, kind: OrganizationKind) -> Option<&str> {
        match kind {
            OrganizationKind::Project => self.project_id.as_deref(),
            OrganizationKind::Section => self.section_id.as_deref(),
        }
    }

    pub fn candidates(&self, kind: OrganizationKind) -> &[OrganizationChoice] {
        match kind {
            OrganizationKind::Project => &self.projects,
            OrganizationKind::Section => &self.sections,
        }
    }
}

pub fn validate_change(
    projects: &[OrganizationChoice],
    sections: &[OrganizationChoice],
    current_project_id: Option<&str>,
    current_section_id: Option<&str>,
    change: &OrganizationMutation,
) -> std::result::Result<(), OrganizationNotSent> {
    for value in [&change.target_id, &change.expected_id] {
        if let Some(id) = value
            && (id.is_empty() || id.chars().count() > 200)
        {
            return Err(OrganizationNotSent("会话分类设置无效".into()));
        }
    }
    let candidates = match change.kind {
        OrganizationKind::Project => projects,
        OrganizationKind::Section => sections,
    };
    if let Some(ref target) = change.target_id
        && !candidates.iter().any(|row| &row.id == target)
    {
        return Err(OrganizationNotSent(
            "目标项目或分区已移除，请刷新后重试".into(),
        ));
    }
    let current = match change.kind {
        OrganizationKind::Project => current_project_id,
        OrganizationKind::Section => current_section_id,
    };
    if current != change.target_id.as_deref() && current != change.expected_id.as_deref() {
        return Err(OrganizationNotSent(
            "会话分类已在其他客户端更新，请刷新后重试".into(),
        ));
    }
    Ok(())
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub struct NativeThreadSummary {
    pub id: String,
    pub cwd: Option<String>,
    pub model_provider: Option<String>,
    pub project_id: Option<String>,
    pub section_id: Option<String>,
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub struct NativeListPage {
    pub data: Vec<OrganizationChoice>,
    pub next_cursor: Option<String>,
}

pub trait NativeSidebarRpc {
    fn thread_read(&mut self, thread_id: &str) -> Result<NativeThreadSummary>;
    fn list_projects(&mut self, cursor: Option<&str>, limit: usize) -> Result<NativeListPage>;
    fn list_sections(&mut self, cursor: Option<&str>, limit: usize) -> Result<NativeListPage>;
    fn update_project(&mut self, thread_id: &str, project_id: &str) -> Result<()>;
    fn move_section(&mut self, thread_id: &str, section_id: Option<&str>) -> Result<()>;
}

fn collect_pages(
    mut fetch: impl FnMut(Option<&str>, usize) -> Result<NativeListPage>,
) -> Result<Vec<OrganizationChoice>> {
    let mut rows = Vec::new();
    let mut seen = BTreeSet::new();
    let mut cursor: Option<String> = None;
    for _ in 0..100 {
        let page = fetch(cursor.as_deref(), 100)?;
        rows.extend(page.data);
        match page.next_cursor {
            None => return Ok(rows),
            Some(next) => {
                if next.is_empty() || !seen.insert(next.clone()) {
                    bail!("原生侧边栏列表已变化，请刷新后重试");
                }
                cursor = Some(next);
            }
        }
    }
    bail!("原生侧边栏列表过长，请在电脑端整理后重试")
}

/// Native sidebar metadata read/move (`organization.py::organization`).
pub fn organization(
    rpc: &mut dyn NativeSidebarRpc,
    identifier: &str,
    change: Option<&OrganizationMutation>,
    expected_cwd: Option<&str>,
) -> Result<OrganizationSnapshot> {
    Uuid::parse_str(identifier).map_err(|_| anyhow::anyhow!("会话标识无效"))?;
    let mut before = rpc.thread_read(identifier)?;
    let cwd_ok = match expected_cwd {
        None => true,
        Some(expected) => before
            .cwd
            .as_deref()
            .is_some_and(|actual| same_rpc_cwd(actual, expected)),
    };
    if before.id != identifier || !cwd_ok {
        return Err(OrganizationNotSent("原会话工作目录已变化，请刷新后重试".into()).into());
    }

    let projects = collect_pages(|cursor, limit| rpc.list_projects(cursor, limit))?;
    let sections = collect_pages(|cursor, limit| rpc.list_sections(cursor, limit))?;

    if let Some(mutation) = change {
        validate_change(
            &projects,
            &sections,
            before.project_id.as_deref(),
            before.section_id.as_deref(),
            mutation,
        )?;
        let current = match mutation.kind {
            OrganizationKind::Project => before.project_id.clone(),
            OrganizationKind::Section => before.section_id.clone(),
        };
        if current != mutation.target_id {
            let fresh = rpc.thread_read(identifier)?;
            let latest = match mutation.kind {
                OrganizationKind::Project => fresh.project_id.clone(),
                OrganizationKind::Section => fresh.section_id.clone(),
            };
            if latest != current
                || fresh.id != before.id
                || fresh.cwd != before.cwd
                || fresh.model_provider != before.model_provider
            {
                return Err(
                    OrganizationNotSent("会话分类已在其他客户端更新，请刷新后重试".into()).into(),
                );
            }
            match mutation.kind {
                OrganizationKind::Project => {
                    rpc.update_project(identifier, mutation.target_id.as_deref().unwrap_or(""))?;
                }
                OrganizationKind::Section => {
                    rpc.move_section(identifier, mutation.target_id.as_deref())?;
                }
            }
        }
        let after = rpc.thread_read(identifier)?;
        let actual = match mutation.kind {
            OrganizationKind::Project => after.project_id.clone(),
            OrganizationKind::Section => after.section_id.clone(),
        };
        if actual != mutation.target_id
            || after.id != before.id
            || after.cwd != before.cwd
            || after.model_provider != before.model_provider
        {
            bail!("原生分类结果待核对，请刷新会话列表");
        }
        before = after;
    }

    Ok(OrganizationSnapshot {
        id: identifier.to_owned(),
        project_id: before.project_id,
        section_id: before.section_id,
        identity: ThreadExecutionIdentity {
            id: before.id,
            cwd: before.cwd,
            model_provider: before.model_provider,
        },
        projects,
        sections,
        status: "confirmed".into(),
    })
}

/// Persist native sidebar write intent before dispatch; uncertain writes remain read-only (`organization_commands.py`).
pub struct OrganizationCommands {
    path: PathBuf,
    lock: Mutex<()>,
    save: JsonSaver,
}

impl OrganizationCommands {
    pub fn new(directory: impl AsRef<Path>) -> Self {
        Self::with_saver(directory, default_private_json_saver())
    }

    pub fn with_saver(directory: impl AsRef<Path>, save: JsonSaver) -> Self {
        Self {
            path: directory.as_ref().join("session-organization.json"),
            lock: Mutex::new(()),
            save,
        }
    }

    pub fn path(&self) -> &Path {
        &self.path
    }

    pub fn native_memberships(&self) -> Result<BTreeSet<String>> {
        let _guard = self.lock.lock().unwrap();
        let entries = read_json_object_or_empty(&self.path, "会话分类记录无效")?;
        let mut out = BTreeSet::new();
        for value in entries.values() {
            let Some(obj) = value.as_object() else {
                continue;
            };
            let status = obj.get("status").and_then(JsonValue::as_str);
            let kind = obj
                .get("change")
                .and_then(JsonValue::as_object)
                .and_then(|c| c.get("kind"))
                .and_then(JsonValue::as_str);
            if status == Some("confirmed")
                && kind == Some("project")
                && let Some(id) = obj.get("id").and_then(JsonValue::as_str)
            {
                out.insert(id.to_owned());
            }
        }
        Ok(out)
    }

    pub fn perform(
        &self,
        identifier: &str,
        command: &OrganizationCommandInput,
        mut read: impl FnMut() -> Result<OrganizationSnapshot>,
        mut dispatch: impl FnMut(&OrganizationMutation) -> Result<OrganizationSnapshot>,
    ) -> Result<OrganizationSnapshot> {
        Uuid::parse_str(identifier).map_err(|_| anyhow::anyhow!("会话标识无效"))?;
        Uuid::parse_str(&command.id).map_err(|_| anyhow::anyhow!("会话分类设置无效"))?;
        let mutation_json = encode_mutation(&command.mutation);

        let _guard = self.lock.lock().unwrap();
        let mut entries = read_json_object_or_empty(&self.path, "会话分类记录无效")?;
        if let Some(old) = entries.get(&command.id).and_then(JsonValue::as_object)
            && (old.get("id").and_then(JsonValue::as_str) != Some(identifier)
                || old.get("change") != Some(&mutation_json))
        {
            bail!("相同请求标识不能用于不同操作");
        }

        let snapshot = read()?;
        let snapshot_identity = encode_identity(&snapshot.identity);

        for entry_val in entries.values_mut() {
            let Some(entry) = entry_val.as_object_mut() else {
                continue;
            };
            if entry.get("id").and_then(JsonValue::as_str) == Some(identifier)
                && entry.get("status").and_then(JsonValue::as_str) == Some("unknown")
            {
                let Some(change_obj) = entry.get("change").and_then(JsonValue::as_object) else {
                    bail!("会话分类记录无效");
                };
                let kind = change_obj
                    .get("kind")
                    .and_then(JsonValue::as_str)
                    .and_then(OrganizationKind::parse)
                    .ok_or_else(|| anyhow::anyhow!("会话分类记录无效"))?;
                let target_id = match change_obj.get("targetId") {
                    Some(JsonValue::Str(s)) => Some(s.as_str()),
                    Some(JsonValue::Null) | None => None,
                    _ => bail!("会话分类记录无效"),
                };
                if snapshot.current_id(kind) != target_id
                    || entry.get("identity") != Some(&snapshot_identity)
                {
                    bail!("此前分类操作仍待核对；不会重复提交，请先在原客户端核对");
                }
                entry.insert("status".into(), JsonValue::Str("confirmed".into()));
            }
        }

        if let Some(old_status) = entries
            .get(&command.id)
            .and_then(JsonValue::as_object)
            .and_then(|o| o.get("status"))
            .and_then(JsonValue::as_str)
            .map(str::to_owned)
        {
            (self.save)(&self.path, &JsonValue::Object(entries))?;
            let mut out = snapshot;
            out.status = old_status;
            return Ok(out);
        }

        validate_change(
            &snapshot.projects,
            &snapshot.sections,
            snapshot.project_id.as_deref(),
            snapshot.section_id.as_deref(),
            &command.mutation,
        )?;
        if snapshot.current_id(command.mutation.kind) == command.mutation.target_id.as_deref() {
            return Ok(snapshot);
        }

        let mut record = BTreeMap::new();
        record.insert("id".into(), JsonValue::Str(identifier.to_owned()));
        record.insert("change".into(), mutation_json);
        record.insert("identity".into(), snapshot_identity);
        record.insert("status".into(), JsonValue::Str("unknown".into()));
        entries.insert(command.id.clone(), JsonValue::Object(record));
        (self.save)(&self.path, &JsonValue::Object(entries.clone()))?;

        match dispatch(&command.mutation) {
            Ok(result) => {
                ensure!(
                    result.status == "confirmed"
                        && result.current_id(command.mutation.kind)
                            == command.mutation.target_id.as_deref()
                        && result.identity == snapshot.identity,
                    "原生分类结果待核对；不会重复提交，请先在原客户端核对"
                );
                if let Some(obj) = entries
                    .get_mut(&command.id)
                    .and_then(JsonValue::as_object_mut)
                {
                    obj.insert("status".into(), JsonValue::Str("confirmed".into()));
                }
                (self.save)(&self.path, &JsonValue::Object(entries))?;
                Ok(result)
            }
            Err(err) => {
                if err.downcast_ref::<OrganizationNotSent>().is_some() {
                    entries.remove(&command.id);
                    (self.save)(&self.path, &JsonValue::Object(entries))?;
                    return Err(err);
                }
                bail!("原生分类结果待核对；不会重复提交，请先在原客户端核对")
            }
        }
    }
}

fn encode_mutation(mutation: &OrganizationMutation) -> JsonValue {
    let mut map = BTreeMap::new();
    map.insert(
        "kind".into(),
        JsonValue::Str(mutation.kind.as_str().to_owned()),
    );
    map.insert(
        "targetId".into(),
        match &mutation.target_id {
            Some(id) => JsonValue::Str(id.clone()),
            None => JsonValue::Null,
        },
    );
    map.insert(
        "expectedId".into(),
        match &mutation.expected_id {
            Some(id) => JsonValue::Str(id.clone()),
            None => JsonValue::Null,
        },
    );
    JsonValue::Object(map)
}

fn encode_identity(identity: &ThreadExecutionIdentity) -> JsonValue {
    let mut map = BTreeMap::new();
    map.insert("id".into(), JsonValue::Str(identity.id.clone()));
    map.insert(
        "cwd".into(),
        match &identity.cwd {
            Some(cwd) => JsonValue::Str(cwd.clone()),
            None => JsonValue::Null,
        },
    );
    map.insert(
        "modelProvider".into(),
        match &identity.model_provider {
            Some(provider) => JsonValue::Str(provider.clone()),
            None => JsonValue::Null,
        },
    );
    JsonValue::Object(map)
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::fs;

    struct FakeNativeRpc {
        thread: NativeThreadSummary,
        calls: Vec<(String, Option<String>)>,
        fail_update_after_apply: bool,
        ignore_update: bool,
        repeat_cursor: bool,
        mutate_during_section_list: bool,
    }

    impl FakeNativeRpc {
        fn new(id: &str) -> Self {
            Self {
                thread: NativeThreadSummary {
                    id: id.to_owned(),
                    cwd: Some("/original".into()),
                    model_provider: Some("original".into()),
                    project_id: Some("p1".into()),
                    section_id: None,
                },
                calls: Vec::new(),
                fail_update_after_apply: false,
                ignore_update: false,
                repeat_cursor: false,
                mutate_during_section_list: false,
            }
        }

        fn write_count(&self) -> usize {
            self.calls
                .iter()
                .filter(|(method, _)| {
                    matches!(
                        method.as_str(),
                        "thread/metadata/update" | "thread/section/move"
                    )
                })
                .count()
        }
    }

    impl NativeSidebarRpc for FakeNativeRpc {
        fn thread_read(&mut self, _thread_id: &str) -> Result<NativeThreadSummary> {
            self.calls.push(("thread/read".into(), None));
            Ok(self.thread.clone())
        }

        fn list_projects(
            &mut self,
            _cursor: Option<&str>,
            _limit: usize,
        ) -> Result<NativeListPage> {
            self.calls.push(("project/list".into(), None));
            if self.repeat_cursor {
                return Ok(NativeListPage {
                    data: vec![],
                    next_cursor: Some("same".into()),
                });
            }
            Ok(NativeListPage {
                data: vec![
                    OrganizationChoice {
                        id: "p1".into(),
                        name: "One".into(),
                    },
                    OrganizationChoice {
                        id: "p2".into(),
                        name: "Two".into(),
                    },
                ],
                next_cursor: None,
            })
        }

        fn list_sections(
            &mut self,
            _cursor: Option<&str>,
            _limit: usize,
        ) -> Result<NativeListPage> {
            self.calls.push(("threadSection/list".into(), None));
            if self.mutate_during_section_list {
                self.thread.project_id = Some("external".into());
            }
            Ok(NativeListPage {
                data: vec![OrganizationChoice {
                    id: "s1".into(),
                    name: "Section".into(),
                }],
                next_cursor: None,
            })
        }

        fn update_project(&mut self, _thread_id: &str, project_id: &str) -> Result<()> {
            self.calls
                .push(("thread/metadata/update".into(), Some(project_id.to_owned())));
            if !self.ignore_update {
                self.thread.project_id = (!project_id.is_empty()).then(|| project_id.to_owned());
            }
            if self.fail_update_after_apply {
                bail!("reply lost");
            }
            Ok(())
        }

        fn move_section(&mut self, _thread_id: &str, section_id: Option<&str>) -> Result<()> {
            self.calls
                .push(("thread/section/move".into(), section_id.map(str::to_owned)));
            self.thread.section_id = section_id.map(str::to_owned);
            Ok(())
        }
    }

    #[test]
    fn read_project_section_move_clear_and_idempotency() -> Result<()> {
        let id = Uuid::new_v4().to_string();
        let mut rpc = FakeNativeRpc::new(&id);

        let read_only = organization(&mut rpc, &id, None, None)?;
        assert_eq!(read_only.project_id.as_deref(), Some("p1"));
        assert_eq!(rpc.write_count(), 0);

        let move_p2 = OrganizationMutation {
            kind: OrganizationKind::Project,
            target_id: Some("p2".into()),
            expected_id: Some("p1".into()),
        };
        assert_eq!(
            organization(&mut rpc, &id, Some(&move_p2), Some("/original"))?
                .project_id
                .as_deref(),
            Some("p2")
        );
        // Repeat of confirmed assignment does not dispatch again
        organization(&mut rpc, &id, Some(&move_p2), Some("/original"))?;
        assert_eq!(rpc.write_count(), 1);

        let clear_project = OrganizationMutation {
            kind: OrganizationKind::Project,
            target_id: None,
            expected_id: Some("p2".into()),
        };
        assert_eq!(
            organization(&mut rpc, &id, Some(&clear_project), Some("/original"))?.project_id,
            None
        );
        assert_eq!(
            rpc.calls.iter().rev().nth(1).unwrap().1.as_deref(),
            Some("")
        );
        assert_eq!(rpc.thread.cwd.as_deref(), Some("/original"));
        assert_eq!(rpc.thread.model_provider.as_deref(), Some("original"));

        let move_sec = OrganizationMutation {
            kind: OrganizationKind::Section,
            target_id: Some("s1".into()),
            expected_id: None,
        };
        assert_eq!(
            organization(&mut rpc, &id, Some(&move_sec), Some("/original"))?
                .section_id
                .as_deref(),
            Some("s1")
        );
        let clear_sec = OrganizationMutation {
            kind: OrganizationKind::Section,
            target_id: None,
            expected_id: Some("s1".into()),
        };
        assert_eq!(
            organization(&mut rpc, &id, Some(&clear_sec), Some("/original"))?.section_id,
            None
        );
        Ok(())
    }

    #[test]
    fn stale_missing_changed_cwd_repeated_cursor_and_concurrent_change_are_rejected() {
        let id = Uuid::new_v4().to_string();
        let mut rpc = FakeNativeRpc::new(&id);

        for (target, expected) in [("gone", "p1"), ("p2", "old")] {
            let mutation = OrganizationMutation {
                kind: OrganizationKind::Project,
                target_id: Some(target.into()),
                expected_id: Some(expected.into()),
            };
            assert!(organization(&mut rpc, &id, Some(&mutation), Some("/original")).is_err());
        }
        assert_eq!(rpc.write_count(), 0);

        rpc.thread.cwd = Some("/different".into());
        rpc.calls.clear();
        let mutation = OrganizationMutation {
            kind: OrganizationKind::Project,
            target_id: Some("p2".into()),
            expected_id: Some("p1".into()),
        };
        let err = organization(&mut rpc, &id, Some(&mutation), Some("/original")).unwrap_err();
        assert!(err.to_string().contains("工作目录"));
        assert_eq!(rpc.calls.len(), 1);

        // Windows extended paths match RPC without relaxing POSIX case
        for (stored, native) in [
            (r"\\?\D:\Work\Project", r"D:\Work\Project"),
            (r"\\?\UNC\server\share\Project", r"\\server\share\Project"),
        ] {
            rpc.thread.cwd = Some(native.into());
            assert_eq!(
                organization(&mut rpc, &id, None, Some(stored)).unwrap().id,
                id
            );
        }
        rpc.thread.cwd = Some("/work/project".into());
        assert!(organization(&mut rpc, &id, None, Some("/work/Project")).is_err());

        // Repeated cursor is rejected
        let mut cursor_rpc = FakeNativeRpc::new(&id);
        cursor_rpc.repeat_cursor = true;
        assert!(organization(&mut cursor_rpc, &id, None, None).is_err());

        // Change during listing is rejected before dispatch
        let mut race_rpc = FakeNativeRpc::new(&id);
        race_rpc.mutate_during_section_list = true;
        let err = organization(&mut race_rpc, &id, Some(&mutation), Some("/original")).unwrap_err();
        assert!(err.to_string().contains("其他客户端"));
        assert_eq!(race_rpc.write_count(), 0);

        // Unconfirmed write result is rejected
        let mut unconfirmed_rpc = FakeNativeRpc::new(&id);
        unconfirmed_rpc.ignore_update = true;
        let err = organization(
            &mut unconfirmed_rpc,
            &id,
            Some(&mutation),
            Some("/original"),
        )
        .unwrap_err();
        assert!(err.to_string().contains("待核对"));
    }

    #[test]
    fn unknown_write_survives_restart_and_new_request_id_without_replay() -> Result<()> {
        let dir = std::env::temp_dir().join(format!("cmb-org-{}", Uuid::new_v4()));
        fs::create_dir_all(&dir)?;
        let id = Uuid::new_v4().to_string();
        let mut rpc = FakeNativeRpc::new(&id);
        let commands = OrganizationCommands::new(&dir);
        let req_id = Uuid::new_v4().to_string();
        let cmd = OrganizationCommandInput {
            id: req_id.clone(),
            mutation: OrganizationMutation {
                kind: OrganizationKind::Project,
                target_id: Some("p2".into()),
                expected_id: Some("p1".into()),
            },
        };
        let mut sent = 0usize;
        let err = commands
            .perform(
                &id,
                &cmd,
                || organization(&mut rpc, &id, None, None),
                |_| {
                    sent += 1;
                    bail!("sent, reply lost; read replica still old")
                },
            )
            .unwrap_err();
        assert!(err.to_string().contains("不会重复提交"));

        for candidate_id in [req_id.clone(), Uuid::new_v4().to_string()] {
            let reloaded = OrganizationCommands::new(&dir);
            let next_cmd = OrganizationCommandInput {
                id: candidate_id,
                mutation: cmd.mutation.clone(),
            };
            let err = reloaded
                .perform(
                    &id,
                    &next_cmd,
                    || organization(&mut rpc, &id, None, None),
                    |_| {
                        sent += 1;
                        bail!("unexpected replay")
                    },
                )
                .unwrap_err();
            assert!(err.to_string().contains("不会重复提交"));
        }
        assert_eq!(sent, 1);
        assert!(commands.native_memberships()?.is_empty());

        rpc.thread.project_id = Some("p2".into());
        let reconciled = commands.perform(
            &id,
            &cmd,
            || organization(&mut rpc, &id, None, None),
            |_| {
                sent += 1;
                bail!("unexpected replay")
            },
        )?;
        assert_eq!(reconciled.status, "confirmed");
        assert!(commands.native_memberships()?.contains(&id));
        assert_eq!(sent, 1);

        // Old confirmed receipt cannot move a later assignment back
        rpc.thread.project_id = Some("p1".into());
        commands.perform(
            &id,
            &cmd,
            || organization(&mut rpc, &id, None, None),
            |_| {
                sent += 1;
                bail!("unexpected replay")
            },
        )?;
        assert_eq!(sent, 1);

        // Prevent request id reuse for a different operation
        let conflict = OrganizationCommandInput {
            id: req_id,
            mutation: OrganizationMutation {
                kind: OrganizationKind::Project,
                target_id: None,
                expected_id: Some("p1".into()),
            },
        };
        let err = commands
            .perform(
                &id,
                &conflict,
                || organization(&mut rpc, &id, None, None),
                |_| bail!("unexpected"),
            )
            .unwrap_err();
        assert!(err.to_string().contains("不同操作"));

        let _ = fs::remove_dir_all(&dir);
        Ok(())
    }

    #[test]
    fn invalid_destination_does_not_create_receipt_file() -> Result<()> {
        let dir = std::env::temp_dir().join(format!("cmb-org-preflight-{}", Uuid::new_v4()));
        fs::create_dir_all(&dir)?;
        let id = Uuid::new_v4().to_string();
        let mut rpc = FakeNativeRpc::new(&id);
        let commands = OrganizationCommands::new(&dir);
        let bad = OrganizationCommandInput {
            id: Uuid::new_v4().to_string(),
            mutation: OrganizationMutation {
                kind: OrganizationKind::Project,
                target_id: Some("gone".into()),
                expected_id: Some("p1".into()),
            },
        };
        let err = commands
            .perform(
                &id,
                &bad,
                || organization(&mut rpc, &id, None, None),
                |_| bail!("unexpected"),
            )
            .unwrap_err();
        assert!(err.to_string().contains("移除"));
        assert!(!commands.path().exists());
        let _ = fs::remove_dir_all(&dir);
        Ok(())
    }
}
