use std::collections::{BTreeMap, BTreeSet};

#[derive(Debug, PartialEq, Eq)]
pub(super) enum Mode {
    Recent {
        turns: Option<usize>,
    },
    Older {
        before: String,
    },
    Range {
        start: String,
        end: String,
    },
    Process {
        key: String,
        before: Option<String>,
        after: Option<String>,
    },
    Body {
        key: String,
        version: Option<String>,
        offset: usize,
        file: Option<usize>,
    },
    Watch {
        wait_ms: u64,
    },
}

#[derive(Debug, PartialEq, Eq)]
pub(super) struct Query {
    pub mode: Mode,
    pub host: Option<String>,
    pub entry: Option<String>,
    pub session_id: Option<String>,
    pub limit: usize,
    pub condition: Option<String>,
    pub known: BTreeMap<String, String>,
    pub omitted: BTreeSet<String>,
    pub held: BTreeSet<String>,
    pub index_only: bool,
    pub scan: Option<String>,
}

fn lower_hex(value: &str, len: usize) -> bool {
    value.len() == len
        && value
            .bytes()
            .all(|c| c.is_ascii_digit() || (b'a'..=b'f').contains(&c))
}

fn key(value: &str) -> bool {
    if let Some(id) = value.strip_prefix("process-") {
        return lower_hex(id, 24);
    }
    value.split_once('-').is_some_and(|(id, part)| {
        lower_hex(id, 24)
            && (part == "error" || !part.is_empty() && part.bytes().all(|c| c.is_ascii_digit()))
    })
}

fn number(value: Option<String>, min: usize, max: usize) -> Result<Option<usize>, ()> {
    let Some(value) = value else { return Ok(None) };
    if value.len() > 9 || !value.bytes().all(|c| c.is_ascii_digit()) {
        return Err(());
    }
    let n = value.parse::<usize>().map_err(|_| ())?;
    (min..=max).contains(&n).then_some(Some(n)).ok_or(())
}

impl Query {
    pub fn parse(raw: &str) -> Result<Self, ()> {
        if raw.len() > 32 * 1024 {
            return Err(());
        }
        let mut fields = BTreeMap::new();
        let mut known = BTreeMap::new();
        let mut omitted = Vec::new();
        let mut held = Vec::new();
        for (name, value) in url::form_urlencoded::parse(raw.as_bytes()) {
            let value = value.into_owned();
            if value.is_empty() && name != "entry" || value.chars().any(char::is_control) {
                return Err(());
            }
            match name.as_ref() {
                "known" => {
                    let (id, version) = value.split_once(':').ok_or(())?;
                    if known.len() >= 100
                        || !key(id)
                        || !lower_hex(version, 24)
                        || known.insert(id.to_owned(), version.to_owned()).is_some()
                    {
                        return Err(());
                    }
                }
                "omitTurn" if omitted.len() < 100 && value.chars().count() <= 512 => {
                    omitted.push(value)
                }
                "heldText" if held.len() < 40 && lower_hex(&value, 24) => held.push(value),
                _ => {
                    if fields.insert(name.into_owned(), value).is_some() {
                        return Err(());
                    }
                }
            }
        }
        for (name, value) in &fields {
            let valid = match name.as_str() {
                "key" | "start" | "end" | "before" => key(value),
                "after" => value == "latest" || key(value),
                "version" | "ifVersion" => lower_hex(value, 24),
                "scan" => lower_hex(value, 32),
                "indexOnly" => value == "1",
                _ => true,
            };
            if !valid {
                return Err(());
            }
        }
        let mode = match fields.remove("mode").as_deref().unwrap_or("recent") {
            "recent" => Mode::Recent {
                turns: number(fields.remove("turnLimit"), 1, 25)?,
            },
            "older" => Mode::Older {
                before: fields.remove("before").ok_or(())?,
            },
            "range" => Mode::Range {
                start: fields.remove("start").ok_or(())?,
                end: fields.remove("end").ok_or(())?,
            },
            "process" if !fields.contains_key("before") || !fields.contains_key("after") => {
                Mode::Process {
                    key: fields.remove("key").ok_or(())?,
                    before: fields.remove("before"),
                    after: fields.remove("after"),
                }
            }
            "body" => Mode::Body {
                key: fields.remove("key").ok_or(())?,
                version: fields.remove("version"),
                offset: number(fields.remove("offset"), 0, 999_999_999)?.unwrap_or(0),
                file: number(fields.remove("fileIndex"), 0, 999_999_999)?,
            },
            "watch" => Mode::Watch {
                wait_ms: number(fields.remove("waitMs"), 0, 8000)?.unwrap_or(0) as u64,
            },
            _ => return Err(()),
        };
        let page = !matches!(mode, Mode::Body { .. } | Mode::Watch { .. });
        if !page && !known.is_empty()
            || !matches!(mode, Mode::Recent { .. }) && !held.is_empty()
            || (!page || matches!(mode, Mode::Process { .. })) && !omitted.is_empty()
        {
            return Err(());
        }
        let limit = if page {
            number(fields.remove("limit"), 1, 100)?.unwrap_or(
                if matches!(mode, Mode::Range { .. }) {
                    100
                } else {
                    20
                },
            )
        } else {
            0
        };
        let index_only = page && fields.remove("indexOnly").is_some();
        let scan = if matches!(mode, Mode::Watch { .. }) {
            None
        } else {
            fields.remove("scan")
        };
        let query = Self {
            mode,
            host: fields.remove("host"),
            entry: fields.remove("entry"),
            session_id: fields.remove("sessionId"),
            limit,
            condition: fields.remove("ifVersion"),
            known,
            index_only,
            scan,
            omitted: omitted.into_iter().collect(),
            held: held.into_iter().collect(),
        };
        fields.is_empty().then_some(query).ok_or(())
    }
}
