use base64::{Engine as _, engine::general_purpose::STANDARD};
use serde::{Deserialize, Serialize};
use std::time::{Duration, Instant};

pub const MAX_PHYSICAL_FRAME_BYTES: usize = 1024 * 1024;
pub const MAX_LOGICAL_MESSAGE_BYTES: usize = 16 * 1024 * 1024;
pub const MAX_FRAGMENTS: u64 = 64;
pub const ASSEMBLY_TIMEOUT: Duration = Duration::from_secs(30);
pub const MAX_SAFE_INTEGER: u64 = 9_007_199_254_740_991;

#[derive(Clone, Debug, Deserialize, Eq, PartialEq, Serialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct RelayIdentity {
    pub bridge_session_id: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub bridge_generation: Option<u64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub recovery_id: Option<String>,
}

#[derive(Clone, Debug, Deserialize, Eq, PartialEq, Serialize)]
#[serde(deny_unknown_fields)]
pub struct RelayChecksum {
    pub algorithm: String,
    pub value: String,
}

#[derive(Clone, Debug, Deserialize, Eq, PartialEq, Serialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct RelayFrame {
    #[serde(rename = "zcode_type")]
    pub zcode_type: String,
    pub bridge_session_id: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub bridge_generation: Option<u64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub recovery_id: Option<String>,
    pub seq: u64,
    pub message_seq: u64,
    pub fragment_index: u64,
    pub fragment_count: u64,
    pub message_bytes: u64,
    pub checksum: RelayChecksum,
    pub data_base64: String,
}

impl RelayFrame {
    pub fn identity(&self) -> RelayIdentity {
        RelayIdentity {
            bridge_session_id: self.bridge_session_id.clone(),
            bridge_generation: self.bridge_generation,
            recovery_id: self.recovery_id.clone(),
        }
    }
}

#[derive(Clone, Debug, Deserialize, Eq, PartialEq, Serialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct RelayAck {
    #[serde(rename = "zcode_type")]
    pub zcode_type: String,
    pub bridge_session_id: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub bridge_generation: Option<u64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub recovery_id: Option<String>,
    pub ack_message_seq: u64,
}

impl RelayAck {
    fn for_identity(identity: &RelayIdentity, message_seq: u64) -> Self {
        Self {
            zcode_type: "rpc-frame-ack".into(),
            bridge_session_id: identity.bridge_session_id.clone(),
            bridge_generation: identity.bridge_generation,
            recovery_id: identity.recovery_id.clone(),
            ack_message_seq: message_seq,
        }
    }
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub enum FrameOutcome {
    Incomplete,
    Duplicate { ack: Option<RelayAck> },
    Complete { bytes: Vec<u8>, ack: RelayAck },
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum FrameError {
    InvalidIdentity,
    ForeignIdentity,
    InvalidType,
    InvalidSequence,
    EmptyMessage,
    SequenceGap,
    MessageGap,
    InvalidFragment,
    OutOfOrderFragment,
    MetadataMismatch,
    InvalidChecksum,
    InvalidBase64,
    EmptyFragment,
    MessageLengthMismatch,
    ChecksumMismatch,
    ConflictingDuplicate,
    StaleFrame,
    AssemblyExpired,
    FrameTooLarge,
    MessageTooLarge,
    TooManyFragments,
    SequenceExhausted,
    Terminal,
}

#[derive(Clone)]
struct ActiveMessage {
    message_seq: u64,
    fragment_count: u64,
    message_bytes: usize,
    checksum: String,
    started_at: Instant,
    fragments: Vec<Vec<u8>>,
    fingerprints: Vec<RelayFrame>,
    staged_bytes: usize,
}

pub struct AckFrameAssembler {
    identity: RelayIdentity,
    expected_seq: u64,
    expected_message_seq: u64,
    active: Option<ActiveMessage>,
    settled_fingerprints: Vec<RelayFrame>,
    last_completed_message_seq: Option<u64>,
    sequence_exhausted: bool,
    message_sequence_exhausted: bool,
    terminal: bool,
}

impl AckFrameAssembler {
    pub fn new(identity: RelayIdentity) -> Result<Self, FrameError> {
        Self::with_sequences(identity, 1, 1)
    }

    pub fn with_sequences(
        identity: RelayIdentity,
        first_seq: u64,
        first_message_seq: u64,
    ) -> Result<Self, FrameError> {
        validate_identity(&identity)?;
        if !valid_sequence(first_seq) || !valid_sequence(first_message_seq) {
            return Err(FrameError::InvalidSequence);
        }
        Ok(Self {
            identity,
            expected_seq: first_seq,
            expected_message_seq: first_message_seq,
            active: None,
            settled_fingerprints: Vec::new(),
            last_completed_message_seq: None,
            sequence_exhausted: false,
            message_sequence_exhausted: false,
            terminal: false,
        })
    }

    pub fn accept(&mut self, frame: RelayFrame) -> Result<FrameOutcome, FrameError> {
        self.accept_at(frame, Instant::now())
    }

    pub fn accept_at(
        &mut self,
        frame: RelayFrame,
        now: Instant,
    ) -> Result<FrameOutcome, FrameError> {
        if self.terminal {
            return Err(FrameError::Terminal);
        }
        self.expire_at(now)?;
        let result = self.accept_validated(frame, now);
        if result.is_err() {
            self.active = None;
            self.terminal = true;
        }
        result
    }

    fn accept_validated(
        &mut self,
        frame: RelayFrame,
        now: Instant,
    ) -> Result<FrameOutcome, FrameError> {
        validate_frame(&frame)?;
        if frame.identity() != self.identity {
            return Err(FrameError::ForeignIdentity);
        }

        if frame.seq < self.expected_seq {
            if let Some(known) = self
                .active
                .as_ref()
                .and_then(|active| {
                    active
                        .fingerprints
                        .iter()
                        .find(|known| known.seq == frame.seq)
                })
                .or_else(|| {
                    self.settled_fingerprints
                        .iter()
                        .find(|known| known.seq == frame.seq)
                })
            {
                if known == &frame {
                    return Ok(FrameOutcome::Duplicate {
                        ack: self.last_completed_ack(),
                    });
                }
                return Err(FrameError::ConflictingDuplicate);
            }
            return Err(FrameError::StaleFrame);
        }
        if self.sequence_exhausted {
            return Err(FrameError::SequenceExhausted);
        }
        if frame.seq > self.expected_seq {
            return Err(FrameError::SequenceGap);
        }
        if self.message_sequence_exhausted {
            return Err(FrameError::SequenceExhausted);
        }

        if let Some(active) = &self.active {
            if frame.message_seq != active.message_seq {
                return Err(FrameError::MessageGap);
            }
            if frame.fragment_count != active.fragment_count
                || frame.message_bytes as usize != active.message_bytes
                || frame.checksum
                    != (RelayChecksum {
                        algorithm: "crc32".into(),
                        value: active.checksum.clone(),
                    })
            {
                return Err(FrameError::MetadataMismatch);
            }
            if frame.fragment_index != active.fragments.len() as u64 {
                return Err(FrameError::OutOfOrderFragment);
            }
        } else {
            if frame.message_seq != self.expected_message_seq {
                return Err(FrameError::MessageGap);
            }
            if frame.fragment_index != 0 {
                return Err(FrameError::OutOfOrderFragment);
            }
            self.active = Some(ActiveMessage {
                message_seq: frame.message_seq,
                fragment_count: frame.fragment_count,
                message_bytes: frame.message_bytes as usize,
                checksum: frame.checksum.value.clone(),
                started_at: now,
                fragments: Vec::with_capacity(frame.fragment_count as usize),
                fingerprints: Vec::with_capacity(frame.fragment_count as usize),
                staged_bytes: 0,
            });
        }

        let bytes = STANDARD
            .decode(&frame.data_base64)
            .map_err(|_| FrameError::InvalidBase64)?;
        if bytes.is_empty() {
            return Err(FrameError::EmptyFragment);
        }
        let active = self.active.as_mut().ok_or(FrameError::Terminal)?;
        let next_size = active
            .staged_bytes
            .checked_add(bytes.len())
            .ok_or(FrameError::MessageTooLarge)?;
        if next_size > active.message_bytes {
            return Err(FrameError::MessageLengthMismatch);
        }
        active.staged_bytes = next_size;
        active.fragments.push(bytes);
        active.fingerprints.push(frame);
        if self.expected_seq == MAX_SAFE_INTEGER {
            self.sequence_exhausted = true;
        } else {
            self.expected_seq += 1;
        }

        let active = self.active.as_ref().ok_or(FrameError::Terminal)?;
        if active.fragments.len() as u64 != active.fragment_count {
            return Ok(FrameOutcome::Incomplete);
        }
        if active.staged_bytes != active.message_bytes {
            self.terminal = true;
            self.active = None;
            return Err(FrameError::MessageLengthMismatch);
        }
        let mut message = Vec::with_capacity(active.message_bytes);
        for fragment in &active.fragments {
            message.extend_from_slice(fragment);
        }
        let actual_checksum = format!("{:08x}", crc32_ieee(&message));
        if actual_checksum != active.checksum {
            self.terminal = true;
            self.active = None;
            return Err(FrameError::ChecksumMismatch);
        }

        let active = self.active.take().ok_or(FrameError::Terminal)?;
        let message_seq = active.message_seq;
        self.settled_fingerprints = active.fingerprints;
        self.last_completed_message_seq = Some(message_seq);
        if message_seq == MAX_SAFE_INTEGER {
            self.message_sequence_exhausted = true;
        } else {
            self.expected_message_seq = message_seq + 1;
        }
        let ack = RelayAck::for_identity(&self.identity, message_seq);
        Ok(FrameOutcome::Complete {
            bytes: message,
            ack,
        })
    }

    pub fn expire(&mut self) -> Result<(), FrameError> {
        self.expire_at(Instant::now())
    }

    pub fn expire_at(&mut self, now: Instant) -> Result<(), FrameError> {
        if self.terminal {
            return Err(FrameError::Terminal);
        }
        let Some(active) = &self.active else {
            return Ok(());
        };
        if now.saturating_duration_since(active.started_at) < ASSEMBLY_TIMEOUT {
            return Ok(());
        }
        self.active = None;
        self.terminal = true;
        Err(FrameError::AssemblyExpired)
    }

    pub fn identity(&self) -> &RelayIdentity {
        &self.identity
    }

    fn last_completed_ack(&self) -> Option<RelayAck> {
        self.last_completed_message_seq
            .map(|message_seq| RelayAck::for_identity(&self.identity, message_seq))
    }
}

pub struct RelayFrameEncoder {
    identity: RelayIdentity,
    next_seq: u64,
    next_message_seq: u64,
    sequence_exhausted: bool,
    message_sequence_exhausted: bool,
}

impl RelayFrameEncoder {
    pub fn new(identity: RelayIdentity) -> Result<Self, FrameError> {
        validate_identity(&identity)?;
        Ok(Self {
            identity,
            next_seq: 1,
            next_message_seq: 1,
            sequence_exhausted: false,
            message_sequence_exhausted: false,
        })
    }

    pub fn encode(&mut self, bytes: &[u8]) -> Result<Vec<RelayFrame>, FrameError> {
        self.encode_with_physical_limit(bytes, MAX_PHYSICAL_FRAME_BYTES)
    }

    fn encode_with_physical_limit(
        &mut self,
        bytes: &[u8],
        physical_limit: usize,
    ) -> Result<Vec<RelayFrame>, FrameError> {
        if self.sequence_exhausted || self.message_sequence_exhausted {
            return Err(FrameError::SequenceExhausted);
        }
        if bytes.is_empty() {
            return Err(FrameError::EmptyMessage);
        }
        if bytes.len() > MAX_LOGICAL_MESSAGE_BYTES {
            return Err(FrameError::MessageTooLarge);
        }
        if physical_limit == 0 || physical_limit > MAX_PHYSICAL_FRAME_BYTES {
            return Err(FrameError::FrameTooLarge);
        }

        let checksum = format!("{:08x}", crc32_ieee(bytes));
        let message_bytes = bytes.len() as u64;
        let mut fragment_count = 1u64;
        let fragment_payload_size = loop {
            if fragment_count > MAX_FRAGMENTS {
                return Err(FrameError::TooManyFragments);
            }
            let last_seq = self
                .next_seq
                .checked_add(fragment_count - 1)
                .filter(|seq| *seq <= MAX_SAFE_INTEGER)
                .ok_or(FrameError::SequenceExhausted)?;
            let payload_size = max_fragment_payload_size(
                &self.identity,
                last_seq,
                self.next_message_seq,
                fragment_count,
                message_bytes,
                &checksum,
                physical_limit,
            )?;
            let required_fragments = bytes.len().div_ceil(payload_size);
            if required_fragments > MAX_FRAGMENTS as usize {
                return Err(FrameError::TooManyFragments);
            }
            if required_fragments <= fragment_count as usize {
                break payload_size;
            }
            fragment_count = required_fragments as u64;
        };

        let last_seq = self
            .next_seq
            .checked_add(fragment_count - 1)
            .filter(|seq| *seq <= MAX_SAFE_INTEGER)
            .ok_or(FrameError::SequenceExhausted)?;
        let mut frames = Vec::with_capacity(fragment_count as usize);
        for fragment_index in 0..fragment_count {
            let offset = (fragment_index as usize)
                .checked_mul(fragment_payload_size)
                .ok_or(FrameError::MessageTooLarge)?;
            let end = offset
                .checked_add(fragment_payload_size)
                .ok_or(FrameError::MessageTooLarge)?
                .min(bytes.len());
            let seq = self
                .next_seq
                .checked_add(fragment_index)
                .filter(|seq| *seq <= MAX_SAFE_INTEGER)
                .ok_or(FrameError::SequenceExhausted)?;
            let frame = RelayFrame {
                zcode_type: "rpc-frame".into(),
                bridge_session_id: self.identity.bridge_session_id.clone(),
                bridge_generation: self.identity.bridge_generation,
                recovery_id: self.identity.recovery_id.clone(),
                seq,
                message_seq: self.next_message_seq,
                fragment_index,
                fragment_count,
                message_bytes,
                checksum: RelayChecksum {
                    algorithm: "crc32".into(),
                    value: checksum.clone(),
                },
                data_base64: STANDARD.encode(&bytes[offset..end]),
            };
            validate_frame(&frame)?;
            if frame_envelope_size(&frame)? > physical_limit {
                return Err(FrameError::FrameTooLarge);
            }
            frames.push(frame);
        }

        self.sequence_exhausted = last_seq == MAX_SAFE_INTEGER;
        if self.sequence_exhausted {
            self.next_seq = MAX_SAFE_INTEGER;
        } else {
            self.next_seq = last_seq + 1;
        }
        self.message_sequence_exhausted = self.next_message_seq == MAX_SAFE_INTEGER;
        if !self.message_sequence_exhausted {
            self.next_message_seq += 1;
        }
        Ok(frames)
    }
}

fn max_fragment_payload_size(
    identity: &RelayIdentity,
    last_seq: u64,
    message_seq: u64,
    fragment_count: u64,
    message_bytes: u64,
    checksum: &str,
    physical_limit: usize,
) -> Result<usize, FrameError> {
    let envelope = RelayFrame {
        zcode_type: "rpc-frame".into(),
        bridge_session_id: identity.bridge_session_id.clone(),
        bridge_generation: identity.bridge_generation,
        recovery_id: identity.recovery_id.clone(),
        seq: last_seq,
        message_seq,
        fragment_index: fragment_count - 1,
        fragment_count,
        message_bytes,
        checksum: RelayChecksum {
            algorithm: "crc32".into(),
            value: checksum.into(),
        },
        data_base64: String::new(),
    };
    let base_size = frame_envelope_size(&envelope)?;
    if base_size >= physical_limit {
        return Err(FrameError::FrameTooLarge);
    }
    let mut low = 0usize;
    let mut high = usize::try_from(message_bytes).map_err(|_| FrameError::MessageTooLarge)?;
    while low < high {
        let middle = low + (high - low).div_ceil(2);
        let encoded_size = middle
            .checked_add(2)
            .and_then(|size| size.checked_div(3))
            .and_then(|size| size.checked_mul(4))
            .ok_or(FrameError::MessageTooLarge)?;
        if base_size + encoded_size <= physical_limit {
            low = middle;
        } else {
            high = middle - 1;
        }
    }
    if low == 0 {
        return Err(FrameError::FrameTooLarge);
    }
    Ok(low)
}

fn frame_envelope_size(frame: &RelayFrame) -> Result<usize, FrameError> {
    let envelope = DataEnvelope {
        kind: "data",
        payload: frame,
        client_ts: MAX_SAFE_INTEGER,
    };
    serde_json::to_vec(&envelope)
        .map(|bytes| bytes.len())
        .map_err(|_| FrameError::FrameTooLarge)
}

#[derive(Serialize)]
struct DataEnvelope<'a> {
    #[serde(rename = "type")]
    kind: &'static str,
    payload: &'a RelayFrame,
    client_ts: u64,
}

fn validate_identity(identity: &RelayIdentity) -> Result<(), FrameError> {
    if !valid_transport_id(&identity.bridge_session_id)
        || identity
            .bridge_generation
            .is_some_and(|generation| generation > MAX_SAFE_INTEGER)
        || identity
            .recovery_id
            .as_deref()
            .is_some_and(|value| !valid_transport_id(value))
    {
        return Err(FrameError::InvalidIdentity);
    }
    Ok(())
}

fn valid_transport_id(value: &str) -> bool {
    !value.is_empty()
        && value.len() <= 128
        && value
            .bytes()
            .all(|byte| byte.is_ascii_alphanumeric() || matches!(byte, b'.' | b'_' | b'~' | b'-'))
}

fn valid_sequence(value: u64) -> bool {
    (1..=MAX_SAFE_INTEGER).contains(&value)
}

fn validate_frame(frame: &RelayFrame) -> Result<(), FrameError> {
    if frame.zcode_type != "rpc-frame" {
        return Err(FrameError::InvalidType);
    }
    validate_identity(&frame.identity())?;
    if !valid_sequence(frame.seq) || !valid_sequence(frame.message_seq) {
        return Err(FrameError::InvalidSequence);
    }
    if frame.fragment_count == 0 || frame.fragment_count > MAX_FRAGMENTS {
        return Err(FrameError::TooManyFragments);
    }
    if frame.fragment_index >= frame.fragment_count {
        return Err(FrameError::InvalidFragment);
    }
    if frame.message_bytes == 0 || frame.message_bytes > MAX_LOGICAL_MESSAGE_BYTES as u64 {
        return Err(FrameError::MessageTooLarge);
    }
    if frame.fragment_count > frame.message_bytes {
        return Err(FrameError::InvalidFragment);
    }
    if frame.checksum.algorithm != "crc32"
        || frame.checksum.value.len() != 8
        || !frame
            .checksum
            .value
            .bytes()
            .all(|byte| byte.is_ascii_digit() || (b'a'..=b'f').contains(&byte))
    {
        return Err(FrameError::InvalidChecksum);
    }
    if frame.data_base64.len() < 4 {
        return Err(FrameError::InvalidBase64);
    }
    if frame.data_base64.len() > MAX_PHYSICAL_FRAME_BYTES {
        return Err(FrameError::FrameTooLarge);
    }
    let data = STANDARD
        .decode(&frame.data_base64)
        .map_err(|_| FrameError::InvalidBase64)?;
    if data.is_empty() {
        return Err(FrameError::EmptyFragment);
    }
    if STANDARD.encode(data) != frame.data_base64 {
        return Err(FrameError::InvalidBase64);
    }
    let envelope = DataEnvelope {
        kind: "data",
        payload: frame,
        client_ts: MAX_SAFE_INTEGER,
    };
    if serde_json::to_vec(&envelope)
        .map_err(|_| FrameError::FrameTooLarge)?
        .len()
        > MAX_PHYSICAL_FRAME_BYTES
    {
        return Err(FrameError::FrameTooLarge);
    }
    Ok(())
}

fn crc32_ieee(bytes: &[u8]) -> u32 {
    let mut crc = u32::MAX;
    for byte in bytes {
        crc ^= u32::from(*byte);
        for _ in 0..8 {
            crc = if crc & 1 == 1 {
                (crc >> 1) ^ 0xedb8_8320
            } else {
                crc >> 1
            };
        }
    }
    !crc
}

#[cfg(test)]
mod tests {
    use super::{
        ASSEMBLY_TIMEOUT, AckFrameAssembler, FrameError, FrameOutcome, MAX_LOGICAL_MESSAGE_BYTES,
        MAX_PHYSICAL_FRAME_BYTES, RelayAck, RelayChecksum, RelayFrame, RelayFrameEncoder,
        RelayIdentity, crc32_ieee, frame_envelope_size,
    };
    use crate::rpc_codec::{RpcRequest, decode_request};
    use base64::{Engine as _, engine::general_purpose::STANDARD};
    use std::time::{Duration, Instant};

    const HELLO_REQUEST_HEX: &str =
        "040406640600010b7a636f64652d6167656e74011368656c6c6f436f6e766572736174696f6e56340400";
    const FIXTURE_DATA_BASE64: &str = "BAQGZAYAAQt6Y29kZS1hZ2VudAETaGVsbG9Db252ZXJzYXRpb25WNAQA";

    fn identity() -> RelayIdentity {
        RelayIdentity {
            bridge_session_id: "fixture-bridge".into(),
            bridge_generation: Some(7),
            recovery_id: Some("fixture-recovery".into()),
        }
    }

    struct FrameMeta<'a> {
        seq: u64,
        message_seq: u64,
        fragment_index: u64,
        fragment_count: u64,
        message_bytes: usize,
        checksum: &'a str,
    }

    fn frame(identity: &RelayIdentity, meta: FrameMeta<'_>, bytes: &[u8]) -> RelayFrame {
        let FrameMeta {
            seq,
            message_seq,
            fragment_index,
            fragment_count,
            message_bytes,
            checksum,
        } = meta;
        RelayFrame {
            zcode_type: "rpc-frame".into(),
            bridge_session_id: identity.bridge_session_id.clone(),
            bridge_generation: identity.bridge_generation,
            recovery_id: identity.recovery_id.clone(),
            seq,
            message_seq,
            fragment_index,
            fragment_count,
            message_bytes: message_bytes as u64,
            checksum: RelayChecksum {
                algorithm: "crc32".into(),
                value: checksum.into(),
            },
            data_base64: STANDARD.encode(bytes),
        }
    }

    fn decode_hex(value: &str) -> Vec<u8> {
        let (pairs, remainder) = value.as_bytes().as_chunks::<2>();
        assert!(remainder.is_empty());
        pairs
            .iter()
            .map(|pair| u8::from_str_radix(std::str::from_utf8(pair).unwrap(), 16).unwrap())
            .collect()
    }

    fn fixture_sequence_one(identity: &RelayIdentity) -> RelayFrame {
        let bytes = [0];
        frame(
            identity,
            FrameMeta {
                seq: 1,
                message_seq: 1,
                fragment_index: 0,
                fragment_count: 1,
                message_bytes: 1,
                checksum: &format!("{:08x}", crc32_ieee(&bytes)),
            },
            &bytes,
        )
    }

    #[test]
    fn upstream_fixture_reassembles_hello_request_and_acks_only_after_verification() {
        let identity = identity();
        let mut assembler = AckFrameAssembler::new(identity.clone()).unwrap();
        let first = fixture_sequence_one(&identity);
        assert!(matches!(
            assembler.accept(first).unwrap(),
            FrameOutcome::Complete {
                ack: RelayAck {
                    ack_message_seq: 1,
                    ..
                },
                ..
            }
        ));

        let bytes = decode_hex(HELLO_REQUEST_HEX);
        let fixture = RelayFrame {
            zcode_type: "rpc-frame".into(),
            bridge_session_id: "fixture-bridge".into(),
            bridge_generation: Some(7),
            recovery_id: Some("fixture-recovery".into()),
            seq: 2,
            message_seq: 2,
            fragment_index: 0,
            fragment_count: 1,
            message_bytes: 42,
            checksum: RelayChecksum {
                algorithm: "crc32".into(),
                value: "e8b14d2a".into(),
            },
            data_base64: FIXTURE_DATA_BASE64.into(),
        };
        assert_eq!(STANDARD.decode(&fixture.data_base64).unwrap(), bytes);
        assert_eq!(format!("{:08x}", crc32_ieee(&bytes)), "e8b14d2a");
        let FrameOutcome::Complete {
            bytes: assembled,
            ack,
        } = assembler.accept(fixture).unwrap()
        else {
            panic!("complete single-fragment message should be delivered");
        };
        assert_eq!(assembled, bytes);
        assert_eq!(
            decode_request(&assembled).unwrap(),
            RpcRequest {
                id: 0,
                channel: "zcode-agent".into(),
                method: "helloConversationV4".into(),
                args: vec![],
            }
        );
        assert_eq!(
            ack,
            RelayAck {
                zcode_type: "rpc-frame-ack".into(),
                bridge_session_id: "fixture-bridge".into(),
                bridge_generation: Some(7),
                recovery_id: Some("fixture-recovery".into()),
                ack_message_seq: 2,
            }
        );
    }

    #[test]
    fn encoder_emits_the_exact_hello_request_frame_fixture() {
        let identity = identity();
        let bytes = decode_hex(HELLO_REQUEST_HEX);
        let mut encoder = RelayFrameEncoder::new(identity.clone()).unwrap();
        let frames = encoder.encode(&bytes).unwrap();
        assert_eq!(frames.len(), 1);
        let frame = &frames[0];
        assert_eq!(frame.seq, 1);
        assert_eq!(frame.message_seq, 1);
        assert_eq!(frame.fragment_index, 0);
        assert_eq!(frame.fragment_count, 1);
        assert_eq!(frame.message_bytes, 42);
        assert_eq!(frame.checksum.value, "e8b14d2a");
        assert_eq!(frame.data_base64, FIXTURE_DATA_BASE64);
        assert_eq!(STANDARD.decode(&frame.data_base64).unwrap(), bytes);
        assert!(frame_envelope_size(frame).unwrap() <= MAX_PHYSICAL_FRAME_BYTES);

        let mut assembler = AckFrameAssembler::new(identity).unwrap();
        let FrameOutcome::Complete {
            bytes: decoded,
            ack,
        } = assembler.accept(frame.clone()).unwrap()
        else {
            panic!("encoder output should be one complete logical message");
        };
        assert_eq!(
            decode_request(&decoded).unwrap().method,
            "helloConversationV4"
        );
        assert_eq!(ack.ack_message_seq, 1);
    }

    #[test]
    fn reassembles_ordered_multi_fragment_message_larger_than_one_mib() {
        let identity = identity();
        let message = (0..MAX_PHYSICAL_FRAME_BYTES + 17)
            .map(|index| (index % 251) as u8)
            .collect::<Vec<_>>();
        assert!(message.len() > MAX_PHYSICAL_FRAME_BYTES);
        assert!(message.len() <= MAX_LOGICAL_MESSAGE_BYTES);
        let split = 700_000;
        let checksum = format!("{:08x}", crc32_ieee(&message));
        let mut assembler = AckFrameAssembler::new(identity.clone()).unwrap();
        let first = frame(
            &identity,
            FrameMeta {
                seq: 1,
                message_seq: 1,
                fragment_index: 0,
                fragment_count: 2,
                message_bytes: message.len(),
                checksum: &checksum,
            },
            &message[..split],
        );
        let second = frame(
            &identity,
            FrameMeta {
                seq: 2,
                message_seq: 1,
                fragment_index: 1,
                fragment_count: 2,
                message_bytes: message.len(),
                checksum: &checksum,
            },
            &message[split..],
        );
        assert!(
            serde_json::to_vec(&first).unwrap().len() < MAX_PHYSICAL_FRAME_BYTES,
            "fixture fragment must fit the physical frame limit"
        );
        assert_eq!(assembler.accept(first).unwrap(), FrameOutcome::Incomplete);
        let FrameOutcome::Complete { bytes, ack } = assembler.accept(second).unwrap() else {
            panic!("final fragment should finish the logical message");
        };
        assert_eq!(bytes, message);
        assert_eq!(ack.ack_message_seq, 1);
    }

    #[test]
    fn encoder_round_trips_a_multi_fragment_message_larger_than_one_mib() {
        let identity = identity();
        let message = (0..MAX_PHYSICAL_FRAME_BYTES + 17)
            .map(|index| (index % 251) as u8)
            .collect::<Vec<_>>();
        let mut encoder = RelayFrameEncoder::new(identity.clone()).unwrap();
        let frames = encoder.encode(&message).unwrap();
        assert!(frames.len() > 1);
        assert!(frames.len() <= 64);
        assert!(
            frames
                .iter()
                .all(|frame| frame_envelope_size(frame).unwrap() <= MAX_PHYSICAL_FRAME_BYTES)
        );

        let mut assembler = AckFrameAssembler::new(identity).unwrap();
        let mut complete = None;
        for frame in frames {
            match assembler.accept(frame).unwrap() {
                FrameOutcome::Incomplete => assert!(complete.is_none()),
                FrameOutcome::Complete { bytes, ack } => complete = Some((bytes, ack)),
                FrameOutcome::Duplicate { .. } => panic!("new encoder frames cannot duplicate"),
            }
        }
        let (bytes, ack) = complete.expect("final frame should complete the message");
        assert_eq!(bytes, message);
        assert_eq!(ack.ack_message_seq, 1);
    }

    #[test]
    fn encoder_rejects_more_than_sixty_four_fragments_without_consuming_sequences() {
        let mut encoder = RelayFrameEncoder::new(identity()).unwrap();
        let oversized = vec![0; MAX_LOGICAL_MESSAGE_BYTES];
        assert_eq!(
            encoder.encode_with_physical_limit(&oversized, 256 * 1024),
            Err(FrameError::TooManyFragments)
        );
        let first = encoder.encode(&[0]).unwrap();
        assert_eq!(first[0].seq, 1);
        assert_eq!(first[0].message_seq, 1);
    }

    #[test]
    fn identical_duplicates_are_idempotent_but_changed_duplicates_are_rejected() {
        let identity = identity();
        let mut assembler = AckFrameAssembler::new(identity.clone()).unwrap();
        let first = fixture_sequence_one(&identity);
        assert!(matches!(
            assembler.accept(first.clone()).unwrap(),
            FrameOutcome::Complete { .. }
        ));
        assert_eq!(
            assembler.accept(first.clone()).unwrap(),
            FrameOutcome::Duplicate {
                ack: Some(RelayAck {
                    zcode_type: "rpc-frame-ack".into(),
                    bridge_session_id: "fixture-bridge".into(),
                    bridge_generation: Some(7),
                    recovery_id: Some("fixture-recovery".into()),
                    ack_message_seq: 1,
                })
            }
        );
        let mut changed = first;
        changed.data_base64 = STANDARD.encode([1]);
        assert_eq!(
            assembler.accept(changed),
            Err(FrameError::ConflictingDuplicate)
        );
    }

    #[test]
    fn frame_and_ack_json_keep_the_upstream_wire_field_names() {
        let identity = identity();
        let frame = fixture_sequence_one(&identity);
        let json = serde_json::to_value(&frame).unwrap();
        assert_eq!(json["zcode_type"], "rpc-frame");
        assert!(json.get("zcodeType").is_none());
        assert_eq!(json["bridgeSessionId"], "fixture-bridge");
        assert_eq!(json["checksum"]["algorithm"], "crc32");

        let ack = RelayAck::for_identity(&identity, 1);
        let json = serde_json::to_value(ack).unwrap();
        assert_eq!(json["zcode_type"], "rpc-frame-ack");
        assert_eq!(json["ackMessageSeq"], 1);
    }

    #[test]
    fn rejects_identity_sequence_fragment_encoding_size_and_crc_faults() {
        let expected_identity = identity();
        let mut foreign = AckFrameAssembler::new(expected_identity.clone()).unwrap();
        let mut foreign_frame = fixture_sequence_one(&expected_identity);
        foreign_frame.bridge_session_id = "someone-else".into();
        assert_eq!(
            foreign.accept(foreign_frame),
            Err(FrameError::ForeignIdentity)
        );

        let mut gap = AckFrameAssembler::new(expected_identity.clone()).unwrap();
        let mut gap_frame = fixture_sequence_one(&expected_identity);
        gap_frame.seq = 2;
        assert_eq!(gap.accept(gap_frame), Err(FrameError::SequenceGap));

        let mut order = AckFrameAssembler::new(expected_identity.clone()).unwrap();
        let mut bad_order = fixture_sequence_one(&expected_identity);
        bad_order.fragment_index = 1;
        assert_eq!(order.accept(bad_order), Err(FrameError::InvalidFragment));

        let mut checksum = AckFrameAssembler::new(expected_identity.clone()).unwrap();
        let mut bad_checksum = fixture_sequence_one(&expected_identity);
        bad_checksum.checksum.value = "00000000".into();
        assert_eq!(
            checksum.accept(bad_checksum),
            Err(FrameError::ChecksumMismatch)
        );

        let mut base64 = AckFrameAssembler::new(expected_identity.clone()).unwrap();
        let mut bad_base64 = fixture_sequence_one(&expected_identity);
        bad_base64.data_base64 = "%%%=".into();
        assert_eq!(base64.accept(bad_base64), Err(FrameError::InvalidBase64));

        let mut limit = AckFrameAssembler::new(expected_identity).unwrap();
        let mut oversized = fixture_sequence_one(&identity());
        oversized.data_base64 = "A".repeat(MAX_PHYSICAL_FRAME_BYTES + 1);
        assert_eq!(limit.accept(oversized), Err(FrameError::FrameTooLarge));

        let mut logical_limit = AckFrameAssembler::new(identity()).unwrap();
        let mut oversized_message = fixture_sequence_one(&identity());
        oversized_message.message_bytes = MAX_LOGICAL_MESSAGE_BYTES as u64 + 1;
        assert_eq!(
            logical_limit.accept(oversized_message),
            Err(FrameError::MessageTooLarge)
        );

        let mut fragment_limit = AckFrameAssembler::new(identity()).unwrap();
        let mut too_many_fragments = fixture_sequence_one(&identity());
        too_many_fragments.fragment_count = 65;
        assert_eq!(
            fragment_limit.accept(too_many_fragments),
            Err(FrameError::TooManyFragments)
        );
    }

    #[test]
    fn rejects_out_of_order_fragments_and_expires_incomplete_messages() {
        let identity = identity();
        let message = b"abcdef";
        let checksum = format!("{:08x}", crc32_ieee(message));
        let mut assembler = AckFrameAssembler::new(identity.clone()).unwrap();
        let now = Instant::now();
        let first = frame(
            &identity,
            FrameMeta {
                seq: 1,
                message_seq: 1,
                fragment_index: 0,
                fragment_count: 2,
                message_bytes: 6,
                checksum: &checksum,
            },
            b"abc",
        );
        assert_eq!(
            assembler.accept_at(first, now).unwrap(),
            FrameOutcome::Incomplete
        );
        let mut out_of_order = frame(
            &identity,
            FrameMeta {
                seq: 2,
                message_seq: 1,
                fragment_index: 0,
                fragment_count: 2,
                message_bytes: 6,
                checksum: &checksum,
            },
            b"def",
        );
        out_of_order.fragment_index = 0;
        assert_eq!(
            assembler.accept_at(out_of_order, now),
            Err(FrameError::OutOfOrderFragment)
        );
        assert_eq!(
            assembler.accept_at(
                frame(
                    &identity,
                    FrameMeta {
                        seq: 2,
                        message_seq: 1,
                        fragment_index: 1,
                        fragment_count: 2,
                        message_bytes: 6,
                        checksum: &checksum,
                    },
                    b"def"
                ),
                now + Duration::from_secs(1),
            ),
            Err(FrameError::Terminal)
        );
        assert_eq!(
            assembler.expire_at(now + ASSEMBLY_TIMEOUT),
            Err(FrameError::Terminal)
        );

        let mut expiring = AckFrameAssembler::new(identity.clone()).unwrap();
        assert_eq!(
            expiring
                .accept_at(
                    frame(
                        &identity,
                        FrameMeta {
                            seq: 1,
                            message_seq: 1,
                            fragment_index: 0,
                            fragment_count: 2,
                            message_bytes: 6,
                            checksum: &checksum,
                        },
                        b"abc"
                    ),
                    now
                )
                .unwrap(),
            FrameOutcome::Incomplete
        );
        assert_eq!(
            expiring.expire_at(now + ASSEMBLY_TIMEOUT),
            Err(FrameError::AssemblyExpired)
        );
        assert_eq!(
            expiring.expire_at(now + ASSEMBLY_TIMEOUT),
            Err(FrameError::Terminal)
        );
    }
}
