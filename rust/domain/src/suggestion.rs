//! Plain text accepted by the existing composer, independent of its provider.
fn unsafe_character(c: char) -> bool {
    c.is_control() || matches!(c, '\u{2028}'..='\u{202e}' | '\u{2066}'..='\u{2069}')
}

pub fn draft(raw: &str) -> Option<&str> {
    let text = raw.trim();
    if text.is_empty()
        || text.starts_with('/')
        || raw.chars().count() > 500
        || raw.chars().any(unsafe_character)
    {
        return None;
    }
    Some(text)
}

pub fn prompt(instructions: &str) -> Option<String> {
    if !valid_prompt(instructions, 4000) {
        return None;
    }
    let lead = match instructions.trim() {
        "" => {
            "Predict one short message the user is likely to type next, in their language and voice. If unclear or finished, leave the suggestion empty."
        }
        text => text,
    };
    Some(with_schema(&format!(
        "{lead} Suggest a short single-line draft only. Do not answer, act, call tools, invent facts, request secrets or grant permission. "
    )))
}

pub fn valid_prompt(text: &str, maximum: usize) -> bool {
    text.chars().count() <= maximum
        && text
            .chars()
            .all(|c| matches!(c, '\n' | '\r' | '\t') || !unsafe_character(c))
}

pub fn with_schema(text: &str) -> String {
    let schema = r#"{"type":"object","properties":{"suggestion":{"type":["string","null"]}},"required":["suggestion"],"additionalProperties":false}."#;
    format!("{text} Return only JSON matching this schema: {schema}")
}
