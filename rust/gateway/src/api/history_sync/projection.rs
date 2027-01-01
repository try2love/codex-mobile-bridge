use super::{Mode, Query, changed, digest, source::Locator};
use axum::response::Response;
use serde_json::{Value, json};
use sha2::{Digest, Sha256};
use std::{
    collections::{HashMap, HashSet},
    ops::Range,
};

const PAGE_BYTES: usize = 192 * 1024;

pub(super) struct Row {
    pub scope: String,
    pub data: Value,
    pub native: Option<Locator>,
    pub edit: Option<bridge_domain::recorded_edit::EditEvidence>,
    pub fork: Option<bridge_codex::live::fork::ForkPoint>,
    pub bytes: usize,
}

impl Row {
    pub fn new(scope: &str, mut data: Value, native: Option<Locator>) -> Self {
        // The public key is stable across appends. Native detail tokens stay in this read.
        let key = format!("{}-0", digest((scope, &data["key"])));
        data["id"] = json!(key);
        data["key"] = json!(key);
        data["detailCursor"] = json!(key);
        data.as_object_mut().unwrap().remove("output");
        if native.is_none() && matches!(data["role"].as_str(), Some("user" | "assistant")) {
            let text = data["text"].as_str().unwrap_or_default();
            let chars = text.chars().count();
            let hash = hex::encode(&Sha256::digest(text.as_bytes())[..12]);
            data["bodyChars"] = json!(chars);
            data["bodyHash"] = json!(hash);
        }
        // A completed turn or corrected clock changes the index, not the saved body.
        let version = digest((
            &data["version"],
            &data["role"],
            &data["kind"],
            &data["phase"],
            &data["text"],
            &data["attachments"],
        ));
        data["version"] = json!(version);
        let bytes = serde_json::to_vec(&data).unwrap();
        Self {
            scope: scope.to_owned(),
            data,
            native,
            edit: None,
            fork: None,
            bytes: bytes.len(),
        }
    }

    pub fn with_edit(mut self, edit: Option<bridge_domain::recorded_edit::EditEvidence>) -> Self {
        if let Some(evidence) = edit {
            self.bytes += serde_json::to_vec(&evidence).expect("recorded edit").len();
            self.edit = Some(evidence);
        }
        self
    }

    pub fn key(&self) -> &str {
        self.data["key"].as_str().unwrap()
    }
    pub fn version(&self) -> &str {
        self.data["version"].as_str().unwrap()
    }
    fn turn(&self) -> &str {
        self.data["turnId"].as_str().unwrap()
    }
    fn process(&self) -> bool {
        (self.data["role"] == "activity" && self.data["kind"] != "imageGeneration")
            || self.data["phase"] == "commentary"
    }

    fn preview(&self, cap: usize) -> Value {
        let mut row = self.data.clone();
        let text = self.data["text"].as_str().unwrap_or_default();
        if text.len() > cap {
            row["text"] = json!(&text[..text.floor_char_boundary(cap)]);
            row["truncated"] = json!(true);
        }
        row
    }
}

pub(super) struct View<'a> {
    pub reviews: super::reviews::Reviews<'a>,
    rows: &'a [Row],
    recent_start: usize,
    conversation: Vec<Value>,
    groups: HashMap<String, Range<usize>>,
    turn_metadata: HashMap<&'a str, Value>,
}

fn field<'a>(row: &'a Value, name: &str) -> &'a str {
    row[name].as_str().unwrap_or_default()
}

fn index_entry(row: &Value) -> Value {
    let mut index = json!({});
    for name in [
        "key",
        "version",
        "role",
        "kind",
        "turnId",
        "turnStatus",
        "turnStartedAt",
        "turnCompletedAt",
        "timestamp",
        "originalQuestion",
        "phase",
        "forkable",
        "editable",
        "forkMessageId",
        "order",
        "detailCursor",
        "processCursor",
        "model",
        "effort",
        "activityType",
        "commandActions",
        "activityInputLength",
        "activityOutputOffset",
        "bodyChars",
        "bodyHash",
        "fileSummary",
    ] {
        if let Some(value) = row.get(name) {
            index[name] = value.clone();
        }
    }
    index
}

fn page_cost(row: &Value) -> usize {
    serde_json::to_vec(row).unwrap().len()
}

fn conditional(query: &Query, rows: Vec<Value>, mut page: Value) -> Value {
    let index: Vec<_> = rows.iter().map(index_entry).collect();
    let mut stable = index.clone();
    if !matches!(query.mode, Mode::Process { .. }) {
        for item in &mut stable {
            item.as_object_mut().unwrap().remove("order");
        }
    }
    let version = digest((&stable, &page));
    let same = query.condition.as_ref() == Some(&version);
    let mut reused = 0;
    let mut unchanged = Vec::new();
    let mut changed = Vec::new();
    for mut row in rows {
        let key = field(&row, "key");
        let text = field(&row, "text");
        if same
            || query
                .known
                .get(key)
                .is_some_and(|v| v == field(&row, "version"))
        {
            unchanged.push(key.to_owned());
            if !query.index_only {
                reused += text.len();
            }
        } else if !query.index_only {
            if !query.held.is_empty() && !text.is_empty() {
                let hash = hex::encode(&Sha256::digest(text.as_bytes())[..12]);
                if query.held.contains(&hash) {
                    row.as_object_mut().unwrap().remove("text");
                    row["textRef"] = json!(hash);
                }
            }
            reused += super::body::prefix(&mut row, query);
            changed.push(row);
        }
    }
    page["version"] = json!(version);
    page["bodySync"] = json!(1);
    page["notModified"] = json!(same);
    page["index"] = Value::Array(index);
    page["unchanged"] = json!(unchanged);
    page["rows"] = Value::Array(changed);
    page["files"] = json!([]);
    if reused != 0 {
        page["reusedBytes"] = json!(reused);
    }
    if query.index_only {
        page["indexOnly"] = json!(true);
    }
    page
}

impl<'a> View<'a> {
    pub fn new(rows: &'a [Row], desktop: bool) -> Self {
        let mut conversation = Vec::new();
        let mut groups = HashMap::new();
        let mut turn_metadata = HashMap::new();
        for row in rows {
            let fields = turn_metadata.entry(row.turn()).or_insert_with(|| json!({}));
            for key in ["turnStatus", "turnStartedAt", "turnCompletedAt"] {
                if let Some(value) = row.data.get(key) {
                    fields[key] = value.clone();
                }
            }
        }
        let mut questions = HashSet::new();
        let mut pos = 0;
        while pos < rows.len() {
            let row = &rows[pos];
            if !row.process() {
                let mut item = row.preview(6000);
                if desktop {
                    item["order"] = json!(pos);
                }
                if item["role"] == "user" {
                    item["originalQuestion"] = json!(questions.insert(row.turn()));
                }
                // Older rollouts omit phase. A recorded completion plus the final
                // assistant row identifies the answer without granting fork/edit.
                if item["role"] == "assistant"
                    && item["phase"].is_null()
                    && item["turnStatus"] == "completed"
                    && rows
                        .get(pos + 1)
                        .is_none_or(|next| next.turn() != row.turn())
                {
                    item["phase"] = json!("final_answer");
                }
                conversation.push(item);
                pos += 1;
                continue;
            }
            let start = pos;
            while pos < rows.len() && rows[pos].turn() == row.turn() && rows[pos].process() {
                pos += 1;
            }
            let key = format!("process-{}", digest((row.turn(), row.key())));
            // Completion and native turn clocks travel on the enclosing turn.
            // Re-keying the group for these updates would reload every saved step.
            let versions: Vec<_> = rows[start..pos]
                .iter()
                .map(|item| {
                    (
                        item.key(),
                        item.version(),
                        &item.data["timestamp"],
                        &item.data["model"],
                        &item.data["effort"],
                    )
                })
                .collect();
            conversation.push(json!({"id":key,"key":key,"processCursor":key,"role":"activity","kind":"processPage",
                "turnId":row.turn(),"order":row.data["order"],"title":"执行过程","text":"", "version":digest(versions)}));
            groups.insert(key, start..pos);
        }
        let reviews = super::reviews::Reviews::new(rows, desktop);
        let conversation = reviews.append(conversation);
        Self {
            reviews,
            rows,
            recent_start: 0,
            conversation,
            groups,
            turn_metadata,
        }
    }

    pub fn enable_message_actions(&mut self) {
        let points: HashMap<_, _> = self
            .rows
            .iter()
            .filter_map(|row| row.fork.as_ref().map(|point| (row.key(), point)))
            .collect();
        for row in &mut self.conversation {
            let Some(point) = points.get(field(row, "key")) else {
                continue;
            };
            if !point.is_input() {
                row["forkable"] = json!(true);
            } else if row["originalQuestion"] == true {
                row["editable"] = json!(true);
            }
        }
    }

    fn apply_turn(&self, row: &mut Value, active: Option<&str>) {
        let id = field(row, "turnId").to_owned();
        if let Some(fields) = self.turn_metadata.get(id.as_str()) {
            for (name, value) in fields.as_object().unwrap() {
                row[name] = value.clone();
            }
        }
        if active == Some(&id) {
            row["turnStatus"] = json!("inProgress");
            row.as_object_mut().unwrap().remove("turnCompletedAt");
        } else if row.get("turnStatus").is_none() {
            row["turnStatus"] = json!("notLoaded");
        }
    }

    fn position(&self, key: &str) -> Option<usize> {
        self.conversation.iter().position(|row| row["key"] == key)
    }

    // Count native rows, including folded tool output. A manual open must
    // cover the two prefetched turns and start at a stable question. The
    // leading turn may still have an earlier input in the next native page.
    pub fn bound_recent(&mut self, budget: usize) {
        let Some(head) = self.rows.first() else {
            return;
        };
        let mut bytes = 0;
        let mut turns = HashSet::new();
        for row in self.rows.iter().rev() {
            bytes += row.bytes;
            turns.insert(row.turn());
            if bytes < budget
                || turns.len() < 2
                || row.turn() == head.turn()
                || row.data["role"] != "user"
                || row.data["kind"] == "steeringUserMessage"
                || matches!(
                    row.data["interaction"].as_str(),
                    Some("response" | "steer" | "supplement")
                )
            {
                continue;
            }
            if let Some(first) = self
                .conversation
                .iter()
                .position(|item| item["key"] == row.key() && item["originalQuestion"] == true)
            {
                self.recent_start = first;
                break;
            }
        }
    }

    fn first(&self, stop: usize, query: &Query) -> usize {
        let rows = &self.conversation[..stop];
        if let Mode::Recent { turns: Some(turns) } = query.mode {
            let mut seen = HashSet::new();
            return rows
                .iter()
                .rposition(|row| {
                    seen.insert(field(row, "turnId"));
                    seen.len() > turns
                })
                .map_or(0, |i| i + 1);
        }
        rows.iter()
            .enumerate()
            .rev()
            .filter(|(_, row)| row["kind"] != "processPage")
            .nth(query.limit - 1)
            .map_or(0, |(i, _)| i)
            .max(self.recent_start)
    }

    pub fn needs_older(&self, query: &Query) -> bool {
        let first = match &query.mode {
            Mode::Body { key, .. } => {
                if let Some(review) = self.reviews.get(key) {
                    return self
                        .rows
                        .first()
                        .is_some_and(|row| row.turn() == review.turn);
                }
                return !self.rows.iter().any(|row| row.key() == key);
            }
            Mode::Process { key, .. } => {
                return self.groups.get(key).is_none_or(|range| range.start == 0);
            }
            Mode::Range { start, end } => {
                if self.position(end).is_none() {
                    return true;
                }
                self.position(start)
            }
            Mode::Older { before } => self.position(before).map(|stop| self.first(stop, query)),
            Mode::Recent { .. } => Some(self.first(self.conversation.len(), query)),
            Mode::Watch { .. } => return false,
        };
        // Read the turn boundary as well as the quota. Otherwise a process or
        // an initial question crossing a native page could change identity.
        first.is_none_or(|i| {
            i == 0 || self.conversation[i]["turnId"] == self.conversation[0]["turnId"]
        })
    }

    pub fn retain_prefix(&self, query: &Query) -> Option<usize> {
        let anchor = match &query.mode {
            Mode::Body { key, file, .. } => {
                if self.reviews.get(key).is_some() {
                    return None;
                }
                // A receipt at the head may still need its invocation on the preceding page.
                if file.is_some()
                    && let Some(head) = self.rows.first()
                    && super::reviews::summary_key(&head.scope, head.turn()) == *key
                {
                    return Some(
                        self.rows
                            .iter()
                            .take_while(|row| row.turn() == head.turn())
                            .count(),
                    );
                }
                return Some(0);
            }
            Mode::Older { before } => before,
            Mode::Range { end, .. } => end,
            Mode::Process { key, .. } => key,
            _ => return None,
        };
        if self.position(anchor).is_some() {
            return None;
        }
        // An activity group can straddle the next native page.
        Some(
            self.groups
                .values()
                .find(|r| r.start == 0)
                .map_or(0, |r| r.end),
        )
    }

    fn deleted(
        &self,
        query: &Query,
        exhaustive: bool,
        missing_range: bool,
        active: Option<&str>,
    ) -> Vec<String> {
        if !exhaustive {
            return vec![];
        }
        let mut keys = query.known.keys().collect::<Vec<_>>();
        if missing_range && let Mode::Range { start, end } = &query.mode {
            keys.extend([start, end]);
        }
        keys.sort();
        keys.dedup();
        keys.into_iter()
            .filter(|key| {
                if let Some(review) = self.reviews.get(key) {
                    return active == Some(review.turn.as_str());
                }
                !self.groups.contains_key(*key)
                    && !self.rows.iter().any(|row| row.key() == key.as_str())
            })
            .cloned()
            .collect()
    }

    pub fn page(
        &self,
        query: &Query,
        more: bool,
        exhaustive: bool,
        active: Option<&str>,
    ) -> Result<Value, Response> {
        if let Mode::Process { key, before, after } = &query.mode {
            return self.process(
                query,
                key,
                before.as_deref(),
                after.as_deref(),
                exhaustive,
                active,
            );
        }
        let source = &self.conversation;
        let is_range = matches!(query.mode, Mode::Range { .. });
        let interval = match &query.mode {
            Mode::Range { start, end } => self
                .position(start)
                .zip(self.position(end))
                .filter(|(a, b)| a <= b)
                .map(|(a, b)| a..b + 1),
            Mode::Older { before } => self
                .position(before)
                .map(|stop| self.first(stop, query)..stop),
            Mode::Recent { .. } => Some(self.first(source.len(), query)..source.len()),
            _ => unreachable!(),
        };
        let reset = interval.is_none();
        let interval = interval.unwrap_or_default();
        let first = interval.start;
        let mut selected: Vec<_> = source[interval].to_vec();
        let mut complete = is_range && !reset;
        if is_range
            && let Some((cut, _)) = selected
                .iter()
                .enumerate()
                .filter(|(_, row)| row["kind"] != "processPage")
                .nth(query.limit)
        {
            selected.truncate(cut);
            complete = false;
        }
        let mut has_more = !is_range && !reset && (first > 0 || more);
        let mut before = selected
            .first()
            .filter(|_| has_more)
            .map(|row| row["key"].clone());
        if matches!(query.mode, Mode::Recent { .. }) && first > 0 {
            let turn = &source[first]["turnId"];
            let extra = source[..first].iter().filter(|row| {
                &row["turnId"] == turn
                    && (row["originalQuestion"] == true || row["kind"] == "processPage")
            });
            selected.splice(0..0, extra.cloned());
        }
        // Compute the boundary before cache hits and user omissions change the wire size.
        let costs = selected.iter().map(page_cost).collect::<Vec<_>>();
        let mut bytes = costs.iter().sum::<usize>();
        let mut start = 0;
        while selected.len() - start > 1 && bytes > PAGE_BYTES {
            if is_range {
                selected.pop();
                bytes -= costs[selected.len()];
                complete = false;
            } else {
                bytes -= costs[start];
                start += 1;
                before = Some(selected[start]["key"].clone());
                has_more = true;
            }
        }
        selected.drain(..start);
        let coverage = json!({"start":selected.first().map(|row| &row["key"]),"end":selected.last().map(|row| &row["key"]),"complete":complete});
        selected.retain(|row| {
            !query.omitted.contains(field(row, "turnId"))
                && !(row["role"] == "fileChanges" && active == row["turnId"].as_str())
        });
        let mut turns = Vec::<Value>::new();
        let mut positions = HashMap::new();
        for row in &mut selected {
            let id = field(row, "turnId").to_owned();
            self.apply_turn(row, active);
            let index = *positions.entry(id.clone()).or_insert_with(|| {
                let mut turn = json!({"id":id,"status":row["turnStatus"],"processes":[]});
                if let Some(start) = row.get("turnStartedAt") {
                    turn["startedAt"] = start.clone();
                }
                if let Some(end) = row.get("turnCompletedAt") {
                    turn["completedAt"] = end.clone();
                }
                turns.push(turn);
                turns.len() - 1
            });
            if row["originalQuestion"] == true
                && let Some(time) = row.get("timestamp")
            {
                turns[index]["questionTime"] = time.clone();
            }
            if row["kind"] == "processPage" {
                turns[index]["processes"]
                    .as_array_mut()
                    .unwrap()
                    .push(json!({
                        "key":row["key"], "version":row["version"], "processCursor":row["key"],
                        "order":row["order"], "title":row["title"]
                    }));
            }
        }
        let deleted = if complete || is_range && reset {
            self.deleted(query, exhaustive, reset, active)
        } else {
            vec![]
        };
        let mut page = conditional(
            query,
            selected,
            json!({"before":before,"hasMore":has_more,"range":coverage,"reset":reset,"turns":turns}),
        );
        page["deleted"] = json!(deleted);
        Ok(page)
    }

    fn process(
        &self,
        query: &Query,
        key: &str,
        before: Option<&str>,
        after: Option<&str>,
        exhaustive: bool,
        active: Option<&str>,
    ) -> Result<Value, Response> {
        let range = self.groups.get(key).ok_or_else(changed)?;
        let group = &self.rows[range.clone()];
        let position = |key: &str| {
            group
                .iter()
                .position(|row| row.key() == key)
                .ok_or_else(changed)
        };
        let latest = after == Some("latest")
            || before.is_none() && after.is_none() && active == Some(group[0].turn());
        let backwards = latest || before.is_some();
        let mut end = before.map(position).transpose()?.unwrap_or(group.len());
        let mut start = if backwards {
            end.saturating_sub(query.limit)
        } else {
            let start = after.map(position).transpose()?.map_or(0, |pos| pos + 1);
            end = end.min(start + query.limit);
            start
        };
        let mut selected = Vec::new();
        let mut bytes = 0;
        for step in 0..end - start {
            let pos = if backwards {
                end - step - 1
            } else {
                start + step
            };
            let row = &group[pos];
            let mut item = row.preview(
                if row.data["kind"] == "reasoning" || row.data["role"] == "assistant" {
                    1200
                } else {
                    180
                },
            );
            item["order"] = json!(pos);
            self.apply_turn(&mut item, active);
            item["hasDetail"] = json!(!field(&row.data, "text").is_empty() || row.native.is_some());
            bytes += page_cost(&item);
            if !selected.is_empty() && bytes > PAGE_BYTES {
                break;
            }
            selected.push(item);
        }
        if backwards {
            selected.reverse();
            start = end - selected.len();
        } else {
            end = start + selected.len();
        }
        if latest {
            let mut held = Vec::new();
            while start > 0 {
                let prior = &group[start - 1];
                if !query
                    .known
                    .get(prior.key())
                    .is_some_and(|v| v == prior.version())
                {
                    break;
                }
                let mut index = index_entry(&prior.data);
                self.apply_turn(&mut index, active);
                index["order"] = json!(start - 1);
                bytes += page_cost(&index);
                if bytes > PAGE_BYTES {
                    break;
                }
                held.push(index);
                start -= 1;
            }
            selected.splice(0..0, held.into_iter().rev());
        }
        let previous = (start > 0 && start < end).then(|| group[start].key());
        let next = (end < group.len() && start < end).then(|| group[end - 1].key());
        let mut page = conditional(
            query,
            selected,
            json!({"previous":previous,"next":next,"hasEarlier":previous.is_some(),"hasMore":next.is_some()}),
        );
        page["deleted"] = json!(self.deleted(query, exhaustive, false, active));
        Ok(page)
    }
}
