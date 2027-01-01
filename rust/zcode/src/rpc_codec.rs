use base64::{Engine as _, engine::general_purpose::STANDARD};
use serde::de::{self, MapAccess, SeqAccess, Visitor};
use serde::{Deserialize, Deserializer};
use serde_json::{Map, Number, Value};
use std::fmt;

pub const MAX_WIRE_BYTES: usize = 16 * 1024 * 1024;
pub const MAX_NESTING_DEPTH: usize = 64;
pub const MAX_COLLECTION_ITEMS: usize = 65_536;
pub const MAX_SAFE_REQUEST_ID: u64 = 9_007_199_254_740_991;

const NESTED_BYTES_MARKER: &str = "__zcode_rpc_nested_uint8array_v1";
const NESTED_BYTES_BASE64: &str = "base64";

#[derive(Clone, Debug, PartialEq)]
pub enum RpcValue {
    Undefined,
    String(String),
    Buffer(Vec<u8>),
    VsBuffer(Vec<u8>),
    Array(Vec<Self>),
    Object(Vec<(String, Self)>),
    Int(i32),
    Number(Number),
    Bool(bool),
    Null,
}

#[derive(Clone, Debug, PartialEq)]
pub struct RpcRequest {
    pub id: u64,
    pub channel: String,
    pub method: String,
    pub args: Vec<RpcValue>,
}

#[derive(Clone, Debug, PartialEq)]
pub struct RpcResponse {
    pub id: u64,
    pub value: RpcValue,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum CodecError {
    TooLarge,
    TooDeep,
    TooManyItems,
    Truncated,
    TrailingBytes,
    UnknownTag(u8),
    InvalidVaruint,
    InvalidUtf8,
    InvalidJson,
    InvalidBinarySentinel,
    InvalidEnvelope,
    InvalidRequestId,
    DuplicateObjectKey,
    UnsupportedValue,
}

impl fmt::Display for CodecError {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter.write_str(match self {
            Self::TooLarge => "ZCode RPC message exceeds the size limit",
            Self::TooDeep => "ZCode RPC value exceeds the nesting limit",
            Self::TooManyItems => "ZCode RPC collection exceeds the item limit",
            Self::Truncated => "ZCode RPC message is truncated",
            Self::TrailingBytes => "ZCode RPC message has trailing bytes",
            Self::UnknownTag(_) => "ZCode RPC value has an unknown type tag",
            Self::InvalidVaruint => "ZCode RPC value has an invalid varuint",
            Self::InvalidUtf8 => "ZCode RPC string is not valid UTF-8",
            Self::InvalidJson => "ZCode RPC JSON value is invalid",
            Self::InvalidBinarySentinel => "ZCode RPC nested binary marker is invalid",
            Self::InvalidEnvelope => "ZCode RPC request or response envelope is invalid",
            Self::InvalidRequestId => "ZCode RPC request ID is invalid",
            Self::DuplicateObjectKey => "ZCode RPC object contains duplicate keys",
            Self::UnsupportedValue => "ZCode RPC value cannot be encoded",
        })
    }
}

impl std::error::Error for CodecError {}

/// Convert a decoded JSON-compatible RPC value without exposing binary payloads.
/// Undefined object members are omitted and undefined array members become null,
/// matching the ChannelClient JSON envelope semantics.
pub fn to_json_value(value: &RpcValue) -> Result<Value, CodecError> {
    fn convert(value: &RpcValue, depth: usize) -> Result<Value, CodecError> {
        if depth > MAX_NESTING_DEPTH {
            return Err(CodecError::TooDeep);
        }
        match value {
            RpcValue::Undefined => Ok(Value::Null),
            RpcValue::String(value) => Ok(Value::String(value.clone())),
            RpcValue::Buffer(_) | RpcValue::VsBuffer(_) => Err(CodecError::UnsupportedValue),
            RpcValue::Array(values) => {
                if values.len() > MAX_COLLECTION_ITEMS {
                    return Err(CodecError::TooManyItems);
                }
                values
                    .iter()
                    .map(|value| {
                        if matches!(value, RpcValue::Undefined) {
                            Ok(Value::Null)
                        } else {
                            convert(value, depth + 1)
                        }
                    })
                    .collect::<Result<Vec<_>, _>>()
                    .map(Value::Array)
            }
            RpcValue::Object(fields) => {
                if fields.len() > MAX_COLLECTION_ITEMS {
                    return Err(CodecError::TooManyItems);
                }
                let mut object = Map::with_capacity(fields.len());
                for (key, value) in fields {
                    if matches!(value, RpcValue::Undefined) {
                        continue;
                    }
                    if object
                        .insert(key.clone(), convert(value, depth + 1)?)
                        .is_some()
                    {
                        return Err(CodecError::DuplicateObjectKey);
                    }
                }
                Ok(Value::Object(object))
            }
            RpcValue::Int(value) => Ok(Value::Number(Number::from(*value))),
            RpcValue::Number(value) => Ok(Value::Number(value.clone())),
            RpcValue::Bool(value) => Ok(Value::Bool(*value)),
            RpcValue::Null => Ok(Value::Null),
        }
    }

    let value = convert(value, 0)?;
    let encoded = serde_json::to_vec(&value).map_err(|_| CodecError::InvalidJson)?;
    if encoded.len() > MAX_WIRE_BYTES {
        return Err(CodecError::TooLarge);
    }
    Ok(value)
}

#[derive(Default)]
struct Writer {
    bytes: Vec<u8>,
}

impl Writer {
    fn append(&mut self, bytes: &[u8]) -> Result<(), CodecError> {
        let length = self
            .bytes
            .len()
            .checked_add(bytes.len())
            .ok_or(CodecError::TooLarge)?;
        if length > MAX_WIRE_BYTES {
            return Err(CodecError::TooLarge);
        }
        self.bytes.extend_from_slice(bytes);
        Ok(())
    }

    fn byte(&mut self, byte: u8) -> Result<(), CodecError> {
        self.append(&[byte])
    }

    fn varuint(&mut self, mut value: u32) -> Result<(), CodecError> {
        while value >= 0x80 {
            self.byte((value as u8 & 0x7f) | 0x80)?;
            value >>= 7;
        }
        self.byte(value as u8)
    }

    fn sized_bytes(&mut self, bytes: &[u8]) -> Result<(), CodecError> {
        if bytes.len() > MAX_WIRE_BYTES {
            return Err(CodecError::TooLarge);
        }
        let length = u32::try_from(bytes.len()).map_err(|_| CodecError::TooLarge)?;
        self.varuint(length)?;
        self.append(bytes)
    }

    fn value(&mut self, value: &RpcValue, depth: usize) -> Result<(), CodecError> {
        if depth > MAX_NESTING_DEPTH {
            return Err(CodecError::TooDeep);
        }
        match value {
            RpcValue::Undefined => self.byte(0),
            RpcValue::String(value) => {
                self.byte(1)?;
                self.sized_bytes(value.as_bytes())
            }
            RpcValue::Buffer(value) => {
                self.byte(2)?;
                self.sized_bytes(value)
            }
            RpcValue::VsBuffer(value) => {
                self.byte(3)?;
                self.sized_bytes(value)
            }
            RpcValue::Array(values) => {
                self.collection_length(values.len())?;
                self.byte(4)?;
                self.varuint(values.len() as u32)?;
                for value in values {
                    self.value(value, depth + 1)?;
                }
                Ok(())
            }
            RpcValue::Object(_) | RpcValue::Number(_) | RpcValue::Bool(_) | RpcValue::Null => {
                self.json_value(value, depth)
            }
            RpcValue::Int(value) => {
                self.byte(6)?;
                self.varuint(*value as u32)
            }
        }
    }

    fn json_value(&mut self, value: &RpcValue, depth: usize) -> Result<(), CodecError> {
        if let RpcValue::Number(number) = value
            && let Some(integer) = number
                .as_i64()
                .and_then(|integer| i32::try_from(integer).ok())
        {
            self.byte(6)?;
            return self.varuint(integer as u32);
        }
        self.byte(5)?;
        let mut json = Vec::new();
        write_json(&mut json, value, depth)?;
        self.sized_bytes(&json)
    }

    fn collection_length(&self, length: usize) -> Result<(), CodecError> {
        if length > MAX_COLLECTION_ITEMS {
            return Err(CodecError::TooManyItems);
        }
        if length > MAX_WIRE_BYTES {
            return Err(CodecError::TooLarge);
        }
        Ok(())
    }
}

fn write_json(output: &mut Vec<u8>, value: &RpcValue, depth: usize) -> Result<(), CodecError> {
    if depth > MAX_NESTING_DEPTH {
        return Err(CodecError::TooDeep);
    }
    match value {
        RpcValue::Undefined => return Err(CodecError::UnsupportedValue),
        RpcValue::String(value) => write_json_string(output, value)?,
        RpcValue::Buffer(value) | RpcValue::VsBuffer(value) => {
            let encoded_length = value
                .len()
                .checked_add(2)
                .and_then(|length| length.checked_div(3))
                .and_then(|length| length.checked_mul(4))
                .ok_or(CodecError::TooLarge)?;
            if encoded_length > MAX_WIRE_BYTES {
                return Err(CodecError::TooLarge);
            }
            output.extend_from_slice(b"{\"");
            output.extend_from_slice(NESTED_BYTES_MARKER.as_bytes());
            output.extend_from_slice(b"\":true,\"");
            output.extend_from_slice(NESTED_BYTES_BASE64.as_bytes());
            output.extend_from_slice(b"\":");
            write_json_string(output, &STANDARD.encode(value))?;
            output.push(b'}');
        }
        RpcValue::Array(values) => {
            if values.len() > MAX_COLLECTION_ITEMS {
                return Err(CodecError::TooManyItems);
            }
            output.push(b'[');
            for (index, value) in values.iter().enumerate() {
                if index > 0 {
                    output.push(b',');
                }
                if matches!(value, RpcValue::Undefined) {
                    output.extend_from_slice(b"null");
                } else {
                    write_json(output, value, depth + 1)?;
                }
                ensure_json_size(output)?;
            }
            output.push(b']');
        }
        RpcValue::Object(fields) => {
            if fields.len() > MAX_COLLECTION_ITEMS {
                return Err(CodecError::TooManyItems);
            }
            let ordered = javascript_property_order(fields)?;
            output.push(b'{');
            let mut first = true;
            for (key, value) in ordered {
                if matches!(value, RpcValue::Undefined) {
                    continue;
                }
                if !first {
                    output.push(b',');
                }
                first = false;
                write_json_string(output, key)?;
                output.push(b':');
                write_json(output, value, depth + 1)?;
                ensure_json_size(output)?;
            }
            output.push(b'}');
        }
        RpcValue::Int(value) => output.extend_from_slice(value.to_string().as_bytes()),
        RpcValue::Number(value) => output.extend_from_slice(value.to_string().as_bytes()),
        RpcValue::Bool(value) => {
            output.extend_from_slice(if *value { &b"true"[..] } else { &b"false"[..] })
        }
        RpcValue::Null => output.extend_from_slice(b"null"),
    }
    ensure_json_size(output)
}

fn write_json_string(output: &mut Vec<u8>, value: &str) -> Result<(), CodecError> {
    output.push(b'"');
    for byte in value.bytes() {
        match byte {
            b'"' => output.extend_from_slice(b"\\\""),
            b'\\' => output.extend_from_slice(b"\\\\"),
            b'\x08' => output.extend_from_slice(b"\\b"),
            b'\x0c' => output.extend_from_slice(b"\\f"),
            b'\n' => output.extend_from_slice(b"\\n"),
            b'\r' => output.extend_from_slice(b"\\r"),
            b'\t' => output.extend_from_slice(b"\\t"),
            byte if byte < 0x20 => {
                const HEX: &[u8; 16] = b"0123456789abcdef";
                output.extend_from_slice(b"\\u00");
                output.push(HEX[usize::from(byte >> 4)]);
                output.push(HEX[usize::from(byte & 0x0f)]);
            }
            byte => output.push(byte),
        }
        ensure_json_size(output)?;
    }
    output.push(b'"');
    ensure_json_size(output)
}

fn ensure_json_size(output: &[u8]) -> Result<(), CodecError> {
    if output.len() > MAX_WIRE_BYTES {
        Err(CodecError::TooLarge)
    } else {
        Ok(())
    }
}

fn javascript_property_order(
    fields: &[(String, RpcValue)],
) -> Result<Vec<(&str, &RpcValue)>, CodecError> {
    let mut seen = std::collections::HashSet::with_capacity(fields.len());
    let mut integer_keys = Vec::new();
    let mut other_keys = Vec::new();
    for (key, value) in fields {
        if !seen.insert(key) {
            return Err(CodecError::DuplicateObjectKey);
        }
        if let Some(index) = javascript_array_index(key) {
            integer_keys.push((index, key.as_str(), value));
        } else {
            other_keys.push((key.as_str(), value));
        }
    }
    integer_keys.sort_by_key(|(index, _, _)| *index);
    Ok(integer_keys
        .into_iter()
        .map(|(_, key, value)| (key, value))
        .chain(other_keys)
        .collect())
}

fn javascript_array_index(key: &str) -> Option<u32> {
    if key.is_empty() || (key.len() > 1 && key.starts_with('0')) {
        return None;
    }
    let value = key.parse::<u32>().ok()?;
    (value != u32::MAX && value.to_string() == key).then_some(value)
}

#[derive(Clone, Debug, PartialEq)]
enum JsonNode {
    Null,
    Bool(bool),
    Number(Number),
    String(String),
    Array(Vec<Self>),
    Object(Vec<(String, Self)>),
}

impl<'de> Deserialize<'de> for JsonNode {
    fn deserialize<D>(deserializer: D) -> Result<Self, D::Error>
    where
        D: Deserializer<'de>,
    {
        struct JsonNodeVisitor;

        impl<'de> Visitor<'de> for JsonNodeVisitor {
            type Value = JsonNode;

            fn expecting(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
                formatter.write_str("a JSON value")
            }

            fn visit_unit<E>(self) -> Result<Self::Value, E>
            where
                E: de::Error,
            {
                Ok(JsonNode::Null)
            }

            fn visit_none<E>(self) -> Result<Self::Value, E>
            where
                E: de::Error,
            {
                Ok(JsonNode::Null)
            }

            fn visit_bool<E>(self, value: bool) -> Result<Self::Value, E>
            where
                E: de::Error,
            {
                Ok(JsonNode::Bool(value))
            }

            fn visit_i64<E>(self, value: i64) -> Result<Self::Value, E>
            where
                E: de::Error,
            {
                Ok(JsonNode::Number(Number::from(value)))
            }

            fn visit_u64<E>(self, value: u64) -> Result<Self::Value, E>
            where
                E: de::Error,
            {
                Ok(JsonNode::Number(Number::from(value)))
            }

            fn visit_f64<E>(self, value: f64) -> Result<Self::Value, E>
            where
                E: de::Error,
            {
                Number::from_f64(value)
                    .map(JsonNode::Number)
                    .ok_or_else(|| E::custom("non-finite JSON number"))
            }

            fn visit_str<E>(self, value: &str) -> Result<Self::Value, E>
            where
                E: de::Error,
            {
                Ok(JsonNode::String(value.to_owned()))
            }

            fn visit_string<E>(self, value: String) -> Result<Self::Value, E>
            where
                E: de::Error,
            {
                Ok(JsonNode::String(value))
            }

            fn visit_seq<A>(self, mut sequence: A) -> Result<Self::Value, A::Error>
            where
                A: SeqAccess<'de>,
            {
                let mut values = Vec::new();
                while let Some(value) = sequence.next_element::<JsonNode>()? {
                    if values.len() == MAX_COLLECTION_ITEMS {
                        return Err(de::Error::custom("too many JSON array items"));
                    }
                    values.push(value);
                }
                Ok(JsonNode::Array(values))
            }

            fn visit_map<A>(self, mut map: A) -> Result<Self::Value, A::Error>
            where
                A: MapAccess<'de>,
            {
                let mut fields: Vec<(String, JsonNode)> = Vec::new();
                while let Some((key, value)) = map.next_entry::<String, JsonNode>()? {
                    if fields.len() == MAX_COLLECTION_ITEMS {
                        return Err(de::Error::custom("too many JSON object items"));
                    }
                    if let Some((_, previous)) = fields
                        .iter_mut()
                        .find(|(name, _)| name.as_str() == key.as_str())
                    {
                        *previous = value;
                    } else {
                        fields.push((key, value));
                    }
                }
                Ok(JsonNode::Object(fields))
            }
        }

        deserializer.deserialize_any(JsonNodeVisitor)
    }
}

pub(crate) fn parse_json(bytes: &[u8], depth: usize) -> Result<RpcValue, CodecError> {
    if depth > MAX_NESTING_DEPTH {
        return Err(CodecError::TooDeep);
    }
    let mut deserializer = serde_json::Deserializer::from_slice(bytes);
    let json = JsonNode::deserialize(&mut deserializer).map_err(|_| CodecError::InvalidJson)?;
    deserializer.end().map_err(|_| CodecError::InvalidJson)?;
    convert_json(json, depth)
}

fn convert_json(json: JsonNode, depth: usize) -> Result<RpcValue, CodecError> {
    if depth > MAX_NESTING_DEPTH {
        return Err(CodecError::TooDeep);
    }
    match json {
        JsonNode::Null => Ok(RpcValue::Null),
        JsonNode::Bool(value) => Ok(RpcValue::Bool(value)),
        JsonNode::Number(value) => Ok(RpcValue::Number(value)),
        JsonNode::String(value) => Ok(RpcValue::String(value)),
        JsonNode::Array(values) => {
            if values.len() > MAX_COLLECTION_ITEMS {
                return Err(CodecError::TooManyItems);
            }
            Ok(RpcValue::Array(
                values
                    .into_iter()
                    .map(|value| convert_json(value, depth + 1))
                    .collect::<Result<_, _>>()?,
            ))
        }
        JsonNode::Object(fields) => {
            if fields.len() > MAX_COLLECTION_ITEMS {
                return Err(CodecError::TooManyItems);
            }
            if fields.len() == 2 {
                let marker = fields
                    .iter()
                    .find(|(key, _)| key == NESTED_BYTES_MARKER)
                    .map(|(_, value)| value);
                let base64 = fields
                    .iter()
                    .find(|(key, _)| key == NESTED_BYTES_BASE64)
                    .map(|(_, value)| value);
                if matches!(marker, Some(JsonNode::Bool(true)))
                    && let Some(JsonNode::String(value)) = base64
                {
                    return STANDARD
                        .decode(value)
                        .map(RpcValue::Buffer)
                        .map_err(|_| CodecError::InvalidBinarySentinel);
                }
            }
            Ok(RpcValue::Object(
                fields
                    .into_iter()
                    .map(|(key, value)| Ok((key, convert_json(value, depth + 1)?)))
                    .collect::<Result<_, CodecError>>()?,
            ))
        }
    }
}

struct Reader<'a> {
    bytes: &'a [u8],
    position: usize,
}

impl<'a> Reader<'a> {
    fn new(bytes: &'a [u8]) -> Result<Self, CodecError> {
        if bytes.len() > MAX_WIRE_BYTES {
            return Err(CodecError::TooLarge);
        }
        Ok(Self { bytes, position: 0 })
    }

    fn byte(&mut self) -> Result<u8, CodecError> {
        let byte = self
            .bytes
            .get(self.position)
            .copied()
            .ok_or(CodecError::Truncated)?;
        self.position += 1;
        Ok(byte)
    }

    fn varuint(&mut self) -> Result<u32, CodecError> {
        let mut value = 0u32;
        for index in 0..5 {
            let byte = self.byte()?;
            let payload = u32::from(byte & 0x7f);
            if index == 4 && payload > 0x0f {
                return Err(CodecError::InvalidVaruint);
            }
            value |= payload << (index * 7);
            if byte & 0x80 == 0 {
                if index > 0 && payload == 0 {
                    return Err(CodecError::InvalidVaruint);
                }
                return Ok(value);
            }
        }
        Err(CodecError::InvalidVaruint)
    }

    fn sized_bytes(&mut self) -> Result<&'a [u8], CodecError> {
        let length = usize::try_from(self.varuint()?).map_err(|_| CodecError::TooLarge)?;
        if length > MAX_WIRE_BYTES {
            return Err(CodecError::TooLarge);
        }
        let end = self
            .position
            .checked_add(length)
            .ok_or(CodecError::TooLarge)?;
        let value = self
            .bytes
            .get(self.position..end)
            .ok_or(CodecError::Truncated)?;
        self.position = end;
        Ok(value)
    }

    fn value(&mut self, depth: usize) -> Result<RpcValue, CodecError> {
        if depth > MAX_NESTING_DEPTH {
            return Err(CodecError::TooDeep);
        }
        match self.byte()? {
            0 => Ok(RpcValue::Undefined),
            1 => String::from_utf8(self.sized_bytes()?.to_vec())
                .map(RpcValue::String)
                .map_err(|_| CodecError::InvalidUtf8),
            2 => Ok(RpcValue::Buffer(self.sized_bytes()?.to_vec())),
            3 => Ok(RpcValue::VsBuffer(self.sized_bytes()?.to_vec())),
            4 => {
                let length = self.collection_length()?;
                if length > self.bytes.len().saturating_sub(self.position) {
                    return Err(CodecError::Truncated);
                }
                (0..length)
                    .map(|_| self.value(depth + 1))
                    .collect::<Result<Vec<_>, _>>()
                    .map(RpcValue::Array)
            }
            5 => {
                let bytes = self.sized_bytes()?;
                parse_json(bytes, depth + 1)
            }
            6 => Ok(RpcValue::Int(self.varuint()? as i32)),
            tag => Err(CodecError::UnknownTag(tag)),
        }
    }

    fn collection_length(&mut self) -> Result<usize, CodecError> {
        let length = usize::try_from(self.varuint()?).map_err(|_| CodecError::TooLarge)?;
        if length > MAX_COLLECTION_ITEMS {
            return Err(CodecError::TooManyItems);
        }
        Ok(length)
    }

    fn done(&self) -> Result<(), CodecError> {
        if self.position == self.bytes.len() {
            Ok(())
        } else {
            Err(CodecError::TrailingBytes)
        }
    }
}

fn request_id_value(id: u64) -> Result<RpcValue, CodecError> {
    if id > MAX_SAFE_REQUEST_ID {
        return Err(CodecError::InvalidRequestId);
    }
    if let Ok(id) = i32::try_from(id) {
        Ok(RpcValue::Int(id))
    } else {
        Ok(RpcValue::Number(Number::from(id)))
    }
}

fn parse_request_id(value: RpcValue) -> Result<u64, CodecError> {
    let value = match value {
        RpcValue::Int(value) if value >= 0 => return Ok(value as u64),
        RpcValue::Number(value) => value,
        _ => return Err(CodecError::InvalidRequestId),
    };
    value
        .as_u64()
        .filter(|value| *value <= MAX_SAFE_REQUEST_ID)
        .ok_or(CodecError::InvalidRequestId)
}

fn encode_header(values: Vec<RpcValue>) -> Result<Writer, CodecError> {
    let mut writer = Writer::default();
    writer.value(&RpcValue::Array(values), 0)?;
    Ok(writer)
}

fn parse_header(reader: &mut Reader<'_>, expected_type: i32) -> Result<Vec<RpcValue>, CodecError> {
    let RpcValue::Array(header) = reader.value(0)? else {
        return Err(CodecError::InvalidEnvelope);
    };
    if header.first() != Some(&RpcValue::Int(expected_type)) {
        return Err(CodecError::InvalidEnvelope);
    }
    Ok(header)
}

pub fn encode_value(value: &RpcValue) -> Result<Vec<u8>, CodecError> {
    let mut writer = Writer::default();
    writer.value(value, 0)?;
    Ok(writer.bytes)
}

pub fn decode_value(bytes: &[u8]) -> Result<RpcValue, CodecError> {
    let mut reader = Reader::new(bytes)?;
    let value = reader.value(0)?;
    reader.done()?;
    Ok(value)
}

pub fn encode_request(
    id: u64,
    channel: &str,
    method: &str,
    args: &[RpcValue],
) -> Result<Vec<u8>, CodecError> {
    if args.len() > MAX_COLLECTION_ITEMS {
        return Err(CodecError::TooManyItems);
    }
    if channel.len() > MAX_WIRE_BYTES || method.len() > MAX_WIRE_BYTES {
        return Err(CodecError::TooLarge);
    }
    let mut writer = encode_header(vec![
        RpcValue::Int(100),
        request_id_value(id)?,
        RpcValue::String(channel.to_owned()),
        RpcValue::String(method.to_owned()),
    ])?;
    writer.byte(4)?;
    writer.varuint(args.len() as u32)?;
    for argument in args {
        writer.value(argument, 1)?;
    }
    Ok(writer.bytes)
}

pub fn decode_request(bytes: &[u8]) -> Result<RpcRequest, CodecError> {
    let mut reader = Reader::new(bytes)?;
    let header = parse_header(&mut reader, 100)?;
    if header.len() != 4 {
        return Err(CodecError::InvalidEnvelope);
    }
    let id = parse_request_id(header[1].clone())?;
    let RpcValue::String(channel) = &header[2] else {
        return Err(CodecError::InvalidEnvelope);
    };
    let RpcValue::String(method) = &header[3] else {
        return Err(CodecError::InvalidEnvelope);
    };
    let RpcValue::Array(args) = reader.value(0)? else {
        return Err(CodecError::InvalidEnvelope);
    };
    reader.done()?;
    Ok(RpcRequest {
        id,
        channel: channel.clone(),
        method: method.clone(),
        args,
    })
}

pub fn encode_response(id: u64, value: &RpcValue) -> Result<Vec<u8>, CodecError> {
    let mut writer = encode_header(vec![RpcValue::Int(201), request_id_value(id)?])?;
    writer.value(value, 0)?;
    Ok(writer.bytes)
}

pub fn decode_response(bytes: &[u8]) -> Result<RpcResponse, CodecError> {
    let (kind, response) = decode_channel_response(bytes)?;
    if kind != 201 {
        return Err(CodecError::InvalidEnvelope);
    }
    Ok(response)
}

pub(crate) fn decode_channel_response(bytes: &[u8]) -> Result<(i32, RpcResponse), CodecError> {
    let mut reader = Reader::new(bytes)?;
    let RpcValue::Array(header) = reader.value(0)? else {
        return Err(CodecError::InvalidEnvelope);
    };
    let [RpcValue::Int(kind @ (201 | 202)), id] = header.as_slice() else {
        return Err(CodecError::InvalidEnvelope);
    };
    let id = parse_request_id(id.clone())?;
    let value = reader.value(0)?;
    reader.done()?;
    Ok((*kind, RpcResponse { id, value }))
}

#[cfg(test)]
mod tests {
    use super::{
        CodecError, MAX_COLLECTION_ITEMS, MAX_NESTING_DEPTH, MAX_SAFE_REQUEST_ID, MAX_WIRE_BYTES,
        RpcRequest, RpcResponse, RpcValue, decode_request, decode_response, decode_value,
        encode_request, encode_response, encode_value,
    };
    use serde_json::Number;

    const HELLO_REQUEST_HEX: &str =
        "040406640600010b7a636f64652d6167656e74011368656c6c6f436f6e766572736174696f6e56340400";
    const HELLO_RESPONSE_HEX: &str = "040206c9010600050b7b226f6b223a747275657d";

    fn hex_bytes(value: &str) -> Vec<u8> {
        let (pairs, remainder) = value.as_bytes().as_chunks::<2>();
        assert!(remainder.is_empty());
        pairs
            .iter()
            .map(|pair| {
                let pair = std::str::from_utf8(pair).unwrap();
                u8::from_str_radix(pair, 16).unwrap()
            })
            .collect()
    }

    fn put_varuint(bytes: &mut Vec<u8>, mut value: u32) {
        while value >= 0x80 {
            bytes.push((value as u8 & 0x7f) | 0x80);
            value >>= 7;
        }
        bytes.push(value as u8);
    }

    #[test]
    fn hello_request_matches_the_upstream_golden_vector() -> Result<(), CodecError> {
        let bytes = encode_request(0, "zcode-agent", "helloConversationV4", &[])?;
        assert_eq!(bytes, hex_bytes(HELLO_REQUEST_HEX));
        assert_eq!(
            decode_request(&bytes)?,
            RpcRequest {
                id: 0,
                channel: "zcode-agent".into(),
                method: "helloConversationV4".into(),
                args: vec![],
            }
        );
        Ok(())
    }

    #[test]
    fn response_parses_a_small_upstream_shaped_json_value() -> Result<(), CodecError> {
        let response = decode_response(&hex_bytes(HELLO_RESPONSE_HEX))?;
        assert_eq!(response.id, 0);
        assert_eq!(
            response.value,
            RpcValue::Object(vec![("ok".into(), RpcValue::Bool(true),)])
        );
        assert_eq!(
            encode_response(response.id, &response.value)?,
            hex_bytes(HELLO_RESPONSE_HEX)
        );
        Ok(())
    }

    #[test]
    fn value_tags_round_trip_and_nested_binary_uses_the_upstream_sentinel() -> Result<(), CodecError>
    {
        for value in [
            RpcValue::Undefined,
            RpcValue::String("hello 世界".into()),
            RpcValue::Buffer(vec![0, 1, 2, 255]),
            RpcValue::VsBuffer(vec![3, 4, 5]),
            RpcValue::Object(vec![("bytes".into(), RpcValue::Buffer(vec![0, 255]))]),
            RpcValue::Int(i32::MIN),
            RpcValue::Number(Number::from(2_147_483_648_u64)),
            RpcValue::Number(Number::from_f64(1.25).unwrap()),
            RpcValue::Bool(false),
            RpcValue::Null,
            RpcValue::Array(vec![
                RpcValue::Int(3),
                RpcValue::String("forced-json".into()),
            ]),
        ] {
            let encoded = encode_value(&value)?;
            assert_eq!(decode_value(&encoded)?, value);
        }

        let object = RpcValue::Object(vec![
            ("bytes".into(), RpcValue::Buffer(vec![0, 255])),
            ("missing".into(), RpcValue::Undefined),
        ]);
        assert_eq!(
            decode_value(&encode_value(&object)?)?,
            RpcValue::Object(vec![("bytes".into(), RpcValue::Buffer(vec![0, 255]))])
        );

        let array = RpcValue::Array(vec![RpcValue::Int(-1), RpcValue::Undefined]);
        assert_eq!(decode_value(&encode_value(&array)?)?, array);
        Ok(())
    }

    #[test]
    fn json_projection_omits_undefined_object_values_and_rejects_binary_payloads() {
        let value = RpcValue::Object(vec![
            ("title".into(), RpcValue::String("fixture".into())),
            ("optional".into(), RpcValue::Undefined),
            (
                "items".into(),
                RpcValue::Array(vec![RpcValue::Undefined, RpcValue::Bool(true)]),
            ),
        ]);
        assert_eq!(
            super::to_json_value(&value).unwrap(),
            serde_json::json!({"title":"fixture","items":[null,true]})
        );
        assert_eq!(
            super::to_json_value(&RpcValue::Buffer(vec![1, 2, 3])),
            Err(CodecError::UnsupportedValue)
        );
    }

    #[test]
    fn request_and_response_round_trip_safe_large_ids() -> Result<(), CodecError> {
        let id = i32::MAX as u64 + 1;
        let request = RpcRequest {
            id,
            channel: "zcode-agent".into(),
            method: "readTree".into(),
            args: vec![RpcValue::Object(vec![(
                "workspacePath".into(),
                RpcValue::String("/fixture".into()),
            )])],
        };
        assert_eq!(
            decode_request(&encode_request(
                request.id,
                &request.channel,
                &request.method,
                &request.args,
            )?)?,
            request
        );
        let response = RpcResponse {
            id,
            value: RpcValue::String("ok".into()),
        };
        assert_eq!(
            decode_response(&encode_response(response.id, &response.value)?)?,
            response
        );
        assert!(encode_request(MAX_SAFE_REQUEST_ID + 1, "c", "m", &[]).is_err());
        Ok(())
    }

    #[test]
    fn rejects_unknown_truncated_overlong_and_trailing_values() {
        assert_eq!(decode_value(&[7]), Err(CodecError::UnknownTag(7)));
        assert_eq!(decode_value(&[1]), Err(CodecError::Truncated));
        assert_eq!(decode_value(&[1, 0x80]), Err(CodecError::Truncated));
        assert_eq!(decode_value(&[1, 0x80, 0]), Err(CodecError::InvalidVaruint));
        assert_eq!(
            decode_value(&[6, 0xff, 0xff, 0xff, 0xff, 0x10]),
            Err(CodecError::InvalidVaruint)
        );
        assert_eq!(decode_value(&[0, 0]), Err(CodecError::TrailingBytes));
        assert_eq!(decode_response(&[0]), Err(CodecError::InvalidEnvelope));
    }

    #[test]
    fn rejects_oversized_lengths_and_collections_before_allocation() {
        let mut oversized_string = vec![1];
        put_varuint(&mut oversized_string, (MAX_WIRE_BYTES + 1) as u32);
        assert_eq!(decode_value(&oversized_string), Err(CodecError::TooLarge));

        let mut oversized_array = vec![4];
        put_varuint(&mut oversized_array, (MAX_COLLECTION_ITEMS + 1) as u32);
        assert_eq!(
            decode_value(&oversized_array),
            Err(CodecError::TooManyItems)
        );

        assert_eq!(
            decode_value(&vec![0; MAX_WIRE_BYTES + 1]),
            Err(CodecError::TooLarge)
        );
    }

    #[test]
    fn rejects_excessive_depth_invalid_json_and_invalid_nested_binary() -> Result<(), CodecError> {
        let mut nested = vec![4, 1];
        for _ in 0..MAX_NESTING_DEPTH + 1 {
            nested.extend_from_slice(&[4, 1]);
        }
        nested.push(0);
        assert_eq!(decode_value(&nested), Err(CodecError::TooDeep));

        let invalid_json = vec![5, 1, b'{'];
        assert_eq!(decode_value(&invalid_json), Err(CodecError::InvalidJson));

        let invalid_binary = RpcValue::Object(vec![
            (
                "__zcode_rpc_nested_uint8array_v1".into(),
                RpcValue::Bool(true),
            ),
            ("base64".into(), RpcValue::String("%%%=".into())),
        ]);
        let bytes = encode_value(&invalid_binary)?;
        assert_eq!(decode_value(&bytes), Err(CodecError::InvalidBinarySentinel));
        Ok(())
    }

    #[test]
    fn rejects_duplicate_object_keys() {
        let value = RpcValue::Object(vec![
            ("same".into(), RpcValue::Int(1)),
            ("same".into(), RpcValue::Int(2)),
        ]);
        assert_eq!(encode_value(&value), Err(CodecError::DuplicateObjectKey));
    }
}
