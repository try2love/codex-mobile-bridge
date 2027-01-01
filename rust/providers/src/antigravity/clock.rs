//! Evidence for the last native planner response. A transcript timestamp is
//! the generation start, so it cannot serve as a completion time.
use super::{Observation, timestamp};
use serde_json::{Value, json};

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct CompletionProbe {
    input: u64,
    last: u64,
    start: i64,
    created: i64,
}

fn instant(value: &Value) -> Option<i64> {
    let millis = match value {
        Value::String(raw) if raw.len() <= 64 => timestamp(raw)?,
        Value::Number(number) => timestamp(&number.to_string())?,
        _ => return None,
    };
    (1..=8_640_000_000_000_000)
        .contains(&millis)
        .then_some(millis)
}

pub(super) fn native_head(summary: &Value) -> Option<(u64, u64, i64)> {
    Some((
        summary["lastUserInputStepIndex"].as_u64()?,
        summary["stepCount"].as_u64()?.checked_sub(1)?,
        instant(&summary["lastUserInputTime"])?,
    ))
}

pub(super) fn annotate(
    summary: &Value,
    last_input: Option<u64>,
    last_step: Option<u64>,
    messages: &mut [Value],
) -> Option<CompletionProbe> {
    let input = last_input?;
    let last = last_step?;
    let start = summary["lastUserInputAt"].as_i64()?;
    if summary["lastUserInputStepIndex"] != input
        || summary["stepCount"].as_u64()?.checked_sub(1)? != last
        || input > last
        || !(1..=8_640_000_000_000_000).contains(&start)
    {
        return None;
    }
    let turn = format!("turn-{input}");
    for row in messages
        .iter_mut()
        .rev()
        .take_while(|row| row["turnId"] == turn)
    {
        row["turnStartedAt"] = json!(start);
    }
    let reply = messages.last()?;
    let created = reply["timestamp"].as_i64()?;
    if reply["turnId"] != turn
        || reply["id"] != format!("step-{last}-assistant")
        || reply["phase"] != "final_answer"
        || reply["turnStatus"] != "completed"
        || summary["archived"] != false
        || created <= 0
    {
        return None;
    }
    Some(CompletionProbe {
        input,
        last,
        start,
        created,
    })
}

impl CompletionProbe {
    pub(super) fn last_step(&self) -> u64 {
        self.last
    }

    pub fn matches(&self, state: &Observation) -> bool {
        !state.active
            && state.requests.is_empty()
            && state.head == Some((self.input, self.last, self.start))
    }

    pub(super) fn completed_at(&self, reply: &Value) -> Option<i64> {
        let [step] = reply["steps"].as_array()?.as_slice() else {
            return None;
        };
        let meta = &step["metadata"];
        let index = meta["sourceTrajectoryStepInfo"].get("stepIndex");
        let created = instant(&meta["createdAt"])?;
        let end = instant(&meta["completedAt"])?;
        (step["type"] == "CORTEX_STEP_TYPE_PLANNER_RESPONSE"
            && step["status"] == "CORTEX_STEP_STATUS_DONE"
            && index.is_none_or(|index| index.as_u64() == Some(self.last))
            && created / 1000 == self.created / 1000
            && end >= created
            && end >= self.start)
            .then_some(end)
    }

    pub fn apply(&self, rows: &mut [Value], end: i64) {
        let turn = format!("turn-{}", self.input);
        for row in rows {
            if row["turnId"] == turn && row["turnStartedAt"] == self.start {
                row["turnCompletedAt"] = json!(end);
            }
        }
    }
}
