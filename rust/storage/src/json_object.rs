//! Parse bounded native JSON without normalizing untouched fields or accepting duplicate keys.
use anyhow::Result;
use serde::{
    Deserializer,
    de::{MapAccess, Visitor},
};
use serde_json::value::RawValue;
use std::{collections::HashMap, fmt};

struct UniqueObject;

impl<'de> Visitor<'de> for UniqueObject {
    type Value = HashMap<String, &'de RawValue>;

    fn expecting(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter.write_str("a JSON object")
    }

    fn visit_map<M: MapAccess<'de>>(self, mut entries: M) -> Result<Self::Value, M::Error> {
        let mut fields = HashMap::new();
        while let Some((name, value)) = entries.next_entry::<String, &RawValue>()? {
            if fields.insert(name, value).is_some() {
                return Err(serde::de::Error::custom("duplicate JSON field"));
            }
        }
        Ok(fields)
    }
}

pub fn unique_json_object(text: &str) -> Result<HashMap<String, &RawValue>> {
    let mut parser = serde_json::Deserializer::from_str(text);
    let value = parser.deserialize_map(UniqueObject)?;
    parser.end()?;
    Ok(value)
}
