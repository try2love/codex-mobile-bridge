//!Bounded, credited download frames shared by relay and connector.

pub const CHUNK: usize = 64 * 1024;
pub const WINDOW: usize = 8;
pub const ID_LENGTH: usize = 43;

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RelayError {
    pub kind: RelayErrorKind,
    pub message: String,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum RelayErrorKind {
    Value,
    Permission,
}

impl RelayError {
    pub fn value(message: impl Into<String>) -> Self {
        Self {
            kind: RelayErrorKind::Value,
            message: message.into(),
        }
    }

    pub fn permission(message: impl Into<String>) -> Self {
        Self {
            kind: RelayErrorKind::Permission,
            message: message.into(),
        }
    }

    pub fn is_permission(&self) -> bool {
        self.kind == RelayErrorKind::Permission
    }
}

impl std::fmt::Display for RelayError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(&self.message)
    }
}

impl std::error::Error for RelayError {}

pub type RelayResult<T> = Result<T, RelayError>;

pub fn is_token_id_43(value: &str) -> bool {
    value.len() == ID_LENGTH
        && value
            .bytes()
            .all(|byte| byte.is_ascii_alphanumeric() || byte == b'_' || byte == b'-')
}

pub fn frame(identifier: &str, data: &[u8]) -> RelayResult<Vec<u8>> {
    if !is_token_id_43(identifier) || data.is_empty() || data.len() > CHUNK {
        return Err(RelayError::value("Invalid download frame"));
    }
    let mut out = Vec::with_capacity(ID_LENGTH + data.len());
    out.extend_from_slice(identifier.as_bytes());
    out.extend_from_slice(data);
    Ok(out)
}

pub fn unpack(data: &[u8]) -> RelayResult<(String, Vec<u8>)> {
    if data.len() <= ID_LENGTH || data.len() > ID_LENGTH + CHUNK {
        return Err(RelayError::value("Invalid download frame size"));
    }
    let identifier = std::str::from_utf8(&data[..ID_LENGTH])
        .map_err(|_| RelayError::value("Invalid download identity"))?;
    if !is_token_id_43(identifier) {
        return Err(RelayError::value("Invalid download identity"));
    }
    Ok((identifier.to_owned(), data[ID_LENGTH..].to_vec()))
}
