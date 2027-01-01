//! Private evidence from an already-authorized history page. These records are
//! never part of a public message or a remote helper request.
use serde::Serialize;
use std::fmt::Write;

#[derive(Debug, Serialize)]
pub enum EditEvidence {
    Call {
        id: String,
        path: Option<String>,
    },
    Result {
        id: String,
        edits: Vec<RecordedEdit>,
    },
    Applied(Vec<RecordedEdit>),
}

#[derive(Debug, Serialize)]
pub struct RecordedEdit {
    pub path: String,
    pub added: usize,
    pub removed: usize,
    pub patch: String,
    pub context: Option<RecordedContext>,
}

#[derive(Debug, Serialize)]
pub struct RecordedContext {
    pub gaps: Vec<usize>,
    pub omitted: Vec<String>,
}

pub fn valid_path(path: &str) -> bool {
    !path.trim().is_empty() && path.chars().count() <= 8192 && !path.chars().any(char::is_control)
}

impl RecordedEdit {
    /// A fragment with no recorded line number deliberately has an unnumbered hunk.
    pub fn replacement(path: &str, before: &str, after: &str, whole: bool) -> Option<Self> {
        if !valid_path(path)
            || before.contains('\0')
            || after.contains('\0')
            || before.len().saturating_add(after.len()) > crate::HistoryFileRequest::MAX_BYTES
        {
            return None;
        }
        let old: Vec<_> = before.lines().take(50_001).collect();
        let new: Vec<_> = after.lines().take(50_001).collect();
        if old.len() > 50_000 || new.len() > 50_000 || old == new {
            return None;
        }
        let head = old.iter().zip(&new).take_while(|(a, b)| a == b).count();
        let tail = old[head..]
            .iter()
            .rev()
            .zip(new[head..].iter().rev())
            .take_while(|(a, b)| a == b)
            .count();
        let from = head.saturating_sub(3);
        let rest = tail.saturating_sub(3);
        let left = old.len() - from - rest;
        let right = new.len() - from - rest;
        let mut patch = if whole {
            let start = |n: usize| from + usize::from(n != 0);
            format!("@@ -{},{left} +{},{right} @@\n", start(left), start(right))
        } else {
            "@@ @@\n".to_owned()
        };
        for (prefix, lines) in [
            (' ', &old[from..head]),
            ('-', &old[head..old.len() - tail]),
            ('+', &new[head..new.len() - tail]),
            (' ', &old[old.len() - tail..old.len() - rest]),
        ] {
            for line in lines {
                writeln!(patch, "{prefix}{line}").ok()?;
            }
        }
        let context = whole.then(|| RecordedContext {
            gaps: vec![from, rest],
            omitted: old[..from]
                .iter()
                .chain(&old[old.len() - rest..])
                .map(|s| (*s).to_owned())
                .collect(),
        });
        Some(Self {
            path: path.to_owned(),
            added: new.len() - head - tail,
            removed: old.len() - head - tail,
            patch,
            context,
        })
    }
}
