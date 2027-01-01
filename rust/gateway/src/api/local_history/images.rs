//! Authorize only references projected from the current provider and session.
//! The provider must revalidate the original event before returning any bytes.
use crate::uploads::{MAX_FILE_BYTES, image_type};
use axum::{
    body::Body,
    http::{StatusCode, header},
    response::{IntoResponse, Response},
};
use serde::Deserialize;
use std::{
    collections::{HashMap, VecDeque},
    sync::Mutex,
};
use uuid::Uuid;

#[derive(Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub(in crate::api) struct ImageQuery {
    pub session_id: String,
    pub download: Option<u8>,
    variant: Option<String>,
}

impl ImageQuery {
    pub fn valid(&self, id: &str) -> bool {
        id.len() == 64
            && id.bytes().all(|b| b.is_ascii_hexdigit())
            && self.download.is_none_or(|n| n == 1)
            && matches!(self.variant.as_deref(), None | Some("original"))
    }
}

struct Reference<T> {
    generation: Uuid,
    session: String,
    source: T,
}

struct Registry<T> {
    order: VecDeque<String>,
    entries: HashMap<String, Reference<T>>,
}

pub(crate) struct Images<T>(Mutex<Registry<T>>);

impl<T> Default for Images<T> {
    fn default() -> Self {
        Self(Mutex::new(Registry {
            order: VecDeque::new(),
            entries: HashMap::new(),
        }))
    }
}

impl<T: Clone> Images<T> {
    pub(crate) fn clear(&self) {
        let mut registry = self.0.lock().unwrap();
        registry.entries.clear();
        registry.order.clear();
    }

    pub(in crate::api) fn remember(
        &self,
        generation: Uuid,
        session: &str,
        images: Vec<(String, T)>,
    ) {
        if images.is_empty() {
            return;
        }
        let mut registry = self.0.lock().unwrap();
        for (id, source) in images {
            let entry = Reference {
                generation,
                session: session.to_owned(),
                source,
            };
            if registry.entries.insert(id.clone(), entry).is_none() {
                registry.order.push_back(id);
            }
            if registry.order.len() > 4096
                && let Some(oldest) = registry.order.pop_front()
            {
                registry.entries.remove(&oldest);
            }
        }
    }

    pub(in crate::api) fn get(&self, generation: Uuid, session: &str, id: &str) -> Option<T> {
        self.0
            .lock()
            .unwrap()
            .entries
            .get(id)
            .filter(|r| r.generation == generation && r.session == session)
            .map(|r| r.source.clone())
    }
}

pub(in crate::api) fn image_response(expected: &str, bytes: Vec<u8>, download: bool) -> Response {
    let Some(mime) =
        image_type(&bytes).filter(|mime| *mime == expected && bytes.len() <= MAX_FILE_BYTES)
    else {
        return super::super::error(StatusCode::BAD_GATEWAY, "历史图片格式或大小无效");
    };
    let disposition = if download {
        "attachment; filename=image"
    } else {
        "inline"
    };
    (
        [
            (header::CONTENT_TYPE, mime),
            (header::CONTENT_DISPOSITION, disposition),
            (header::CACHE_CONTROL, "private, no-store"),
        ],
        Body::from(bytes),
    )
        .into_response()
}
