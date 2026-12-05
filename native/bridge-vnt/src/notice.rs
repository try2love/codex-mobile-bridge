use anyhow::{Result, ensure};
use base64::{Engine, engine::general_purpose::STANDARD};
use uuid::Uuid;

const CHUNK: usize = 32768;
const HEADER: usize = 4 + 48;
const TAG: usize = 16;
pub const MAX_REPLY: usize = 700_000;
pub const MAX_READ: usize = 4096;

pub struct Request<'a> {
    pub origin: &'a str,
    pub binding: Uuid,
    pub id: Uuid,
    pub private: &'a [u8; 32],
    pub remote: &'a [u8; 32],
}

impl Request<'_> {
    pub async fn fetch(
        &self,
        client: &reqwest::Client,
        token: &str,
        marker: Option<&[u8]>,
    ) -> Result<serde_json::Value> {
        let operation = if marker.is_some() { "read" } else { "snapshot" };
        let mut input = serde_json::json!({"request_id": self.id.to_string()});
        if let Some(marker) = marker {
            input["ciphertext"] = self.seal_read(marker)?.into();
        }
        let mut response = client
            .post(format!(
                "{}/v1/notifications/{}/{operation}",
                self.origin, self.binding
            ))
            .bearer_auth(token)
            .json(&input)
            .send()
            .await?
            .error_for_status()?;
        ensure!(
            response.status() == reqwest::StatusCode::OK,
            "invalid notification response"
        );
        let mut json = Vec::new();
        while let Some(chunk) = response.chunk().await? {
            ensure!(
                json.len() + chunk.len() <= MAX_REPLY,
                "notification too large"
            );
            json.extend_from_slice(&chunk);
        }
        let value: serde_json::Value = serde_json::from_slice(&json)?;
        let ciphertext = value["ciphertext"]
            .as_str()
            .ok_or_else(|| anyhow::anyhow!("missing notification ciphertext"))?;
        self.open_reply(ciphertext, marker.is_some())
    }

    pub fn seal_read(&self, body: &[u8]) -> Result<String> {
        ensure!(
            !body.is_empty() && body.len() <= MAX_READ,
            "invalid notification size"
        );
        self.seal(1, body)
    }

    #[cfg(feature = "test-fixture")]
    pub fn seal_fixture_reply(&self, body: &serde_json::Value, read: bool) -> Result<String> {
        let body = serde_json::to_vec(body)?;
        ensure!(body.len() <= 512_000, "notification too large");
        self.seal(if read { 3 } else { 2 }, &body)
    }

    fn seal(&self, operation: u8, body: &[u8]) -> Result<String> {
        let size = (body.len() as u32).to_be_bytes();
        let prologue = self.prologue(operation, size)?;
        let mut noise = self.noise(&prologue)?.build_initiator()?;
        let mut wire = vec![0; HEADER + body.len() + TAG * body.len().div_ceil(CHUNK)];
        wire[..4].copy_from_slice(&size);
        ensure!(
            noise.write_message(&[], &mut wire[4..HEADER])? == 48,
            "invalid notification handshake"
        );
        let mut noise = noise.into_transport_mode()?;
        let mut offset = HEADER;
        for chunk in body.chunks(CHUNK) {
            let end = offset + chunk.len() + TAG;
            ensure!(
                noise.write_message(chunk, &mut wire[offset..end])? == chunk.len() + TAG,
                "invalid notification length"
            );
            offset = end;
        }
        Ok(STANDARD.encode(wire))
    }

    pub fn open_reply(&self, ciphertext: &str, read: bool) -> Result<serde_json::Value> {
        ensure!(ciphertext.len() <= MAX_REPLY, "notification too large");
        let wire = STANDARD.decode(ciphertext)?;
        ensure!(wire.len() >= HEADER, "invalid notification envelope");
        let size: [u8; 4] = wire[..4].try_into()?;
        let length = u32::from_be_bytes(size) as usize;
        ensure!(
            length > 0
                && length <= 512_000
                && wire.len() == HEADER + length + TAG * length.div_ceil(CHUNK),
            "invalid notification length"
        );
        let prologue = self.prologue(if read { 3 } else { 2 }, size)?;
        let mut noise = self.noise(&prologue)?.build_responder()?;
        ensure!(
            noise.read_message(&wire[4..HEADER], &mut [])? == 0,
            "invalid notification handshake"
        );
        let mut noise = noise.into_transport_mode()?;
        let mut body = vec![0; length];
        let mut offset = HEADER;
        for chunk in body.chunks_mut(CHUNK) {
            let end = offset + chunk.len() + TAG;
            ensure!(
                noise.read_message(&wire[offset..end], chunk)? == chunk.len(),
                "invalid notification chunk"
            );
            offset = end;
        }
        Ok(serde_json::from_slice(&body)?)
    }

    fn prologue(&self, operation: u8, size: [u8; 4]) -> Result<Vec<u8>> {
        let mut data = b"bridge/notifications/v1\0".to_vec();
        data.extend_from_slice(&u16::try_from(self.origin.len())?.to_be_bytes());
        data.extend_from_slice(self.origin.as_bytes());
        data.extend_from_slice(self.binding.as_bytes());
        data.extend_from_slice(self.id.as_bytes());
        data.push(operation);
        data.extend_from_slice(&size);
        Ok(data)
    }

    fn noise<'a>(&'a self, prologue: &'a [u8]) -> Result<snow::Builder<'a>> {
        Ok(
            snow::Builder::new("Noise_K_25519_ChaChaPoly_BLAKE2s".parse()?)
                .prologue(prologue)?
                .local_private_key(self.private)?
                .remote_public_key(self.remote)?,
        )
    }
}

pub async fn events(
    client: &reqwest::Client,
    origin: &str,
    binding: Uuid,
    token: &str,
) -> Result<reqwest::Response> {
    let response = client
        .get(format!("{origin}/v1/notifications/{binding}/events"))
        .bearer_auth(token)
        .timeout(std::time::Duration::from_secs(1800))
        .send()
        .await?
        .error_for_status()?;
    ensure!(
        response.status() == reqwest::StatusCode::OK
            && response
                .headers()
                .get(reqwest::header::CONTENT_TYPE)
                .and_then(|value| value.to_str().ok())
                == Some("text/event-stream"),
        "invalid notification event stream"
    );
    Ok(response)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn opens_desktop_python_reply_for_exact_request_and_operation() {
        let fixture = "AAAAENvScxbq888kykQayykNuGPqayuvgiSlfKX7vR4enfML4yZpYwEBF+NDwzmkMimt+4y9XkwuoxP2wMFzyhnHS0bjJm8DKt5mnB7QldbVcFh9";
        let remote = [
            0x57, 0xdb, 0x4b, 0x35, 0x9f, 0x23, 0xae, 0x5e, 0x14, 0x6e, 0x4e, 0x25, 0x12, 0x05,
            0x67, 0x04, 0x72, 0x25, 0x06, 0x34, 0x8c, 0x15, 0x0c, 0x14, 0x75, 0x3d, 0x0c, 0x93,
            0x3d, 0x04, 0xd4, 0x21,
        ];
        let mut request = Request {
            origin: "https://relay.example.test",
            binding: "00000000-0000-4000-8000-000000000001".parse().unwrap(),
            id: "00000000-0000-4000-8000-000000000002".parse().unwrap(),
            private: &[7; 32],
            remote: &remote,
        };
        assert_eq!(
            request.open_reply(fixture, false).unwrap(),
            serde_json::json!({"enabled": true})
        );
        assert!(request.open_reply(fixture, true).is_err());
        assert!(
            request
                .open_reply(&fixture[..fixture.len() - 4], false)
                .is_err()
        );
        request.id = Uuid::new_v4();
        assert!(request.open_reply(fixture, false).is_err());
    }
}
