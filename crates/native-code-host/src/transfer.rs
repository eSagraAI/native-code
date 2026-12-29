//! Conversations too large for one response, handed over in pieces. Offsets
//! count UTF-16 units, which is what the protocol has always used.
use rand::random;
use serde_json::{Value, json};
use std::{
    collections::HashMap,
    sync::Mutex,
    time::{Duration, Instant},
};

const INLINE_BYTES: usize = 4 * 1024 * 1024;
const CHUNK_BYTES: usize = 4 * 1024 * 1024;
const LIFETIME: Duration = Duration::from_secs(120);
const MAX_TRANSFERS: usize = 8;

struct Transfer {
    device: String,
    session: String,
    text: String,
    units: usize,
    used: Instant,
    /// Where each piece starts, in bytes, by its UTF-16 offset.
    starts: HashMap<usize, usize>,
}

#[derive(Default)]
pub struct Transfers(Mutex<HashMap<String, Transfer>>);

/// The most text from `from` whose JSON stays under the chunk limit.
fn piece(text: &str, from: usize) -> usize {
    let mut size = 0;
    for (at, c) in text[from..].char_indices() {
        size += match c {
            '"' | '\\' | '\n' | '\r' | '\t' => 2,
            c if c < ' ' => 6,
            c => c.len_utf8(),
        };
        if size > CHUNK_BYTES {
            return from + at;
        }
    }
    text.len()
}

impl Transfers {
    pub fn offer(&self, device: &str, session: &str, value: Value) -> Value {
        let text = value.to_string();
        if text.len() <= INLINE_BYTES {
            return value;
        }
        let mut transfers = self.0.lock().unwrap_or_else(|error| error.into_inner());
        transfers.retain(|_, transfer| transfer.used.elapsed() < LIFETIME);
        while transfers.len() >= MAX_TRANSFERS {
            let oldest = transfers
                .iter()
                .min_by_key(|(_, transfer)| transfer.used)
                .map(|(id, _)| id.clone());
            transfers.remove(&oldest.unwrap_or_default());
        }
        let id = format!("{:032x}", random::<u128>());
        let units = text.encode_utf16().count();
        transfers.insert(
            id.clone(),
            Transfer {
                device: device.into(),
                session: session.into(),
                text,
                units,
                used: Instant::now(),
                starts: HashMap::from([(0, 0)]),
            },
        );
        json!({"kind":"chunked","transfer":id,"length":units})
    }

    pub fn chunk(&self, device: &str, params: &Value) -> Result<Value, String> {
        let mut transfers = self.0.lock().unwrap_or_else(|error| error.into_inner());
        let transfer = transfers
            .get_mut(params["transfer"].as_str().unwrap_or_default())
            .filter(|transfer| {
                transfer.used.elapsed() < LIFETIME
                    && transfer.device == device
                    && params["sessionId"] == transfer.session.as_str()
            })
            .ok_or("Session transfer expired; reload the session")?;
        let offset = params["offset"].as_u64().unwrap_or(u64::MAX) as usize;
        let start = *transfer
            .starts
            .get(&offset)
            .filter(|_| offset < transfer.units)
            .ok_or("Invalid session transfer offset")?;
        let end = piece(&transfer.text, start);
        let data = &transfer.text[start..end];
        transfer
            .starts
            .insert(offset + data.encode_utf16().count(), end);
        transfer.used = Instant::now();
        Ok(json!({"data":data}))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_large_conversation_arrives_whole_and_only_at_its_own_desktop() {
        let transfers = Transfers::default();
        let value = json!({"text":"línea \"😀\"\n".repeat(700_000)});
        let offer = transfers.offer("pc", "s", value.clone());
        assert_eq!(offer["kind"], "chunked");
        let ask =
            |offset: usize| json!({"sessionId":"s","transfer":offer["transfer"],"offset":offset});
        assert!(transfers.chunk("other", &ask(0)).is_err());
        assert!(transfers.chunk("pc", &ask(1)).is_err());
        let (mut text, mut offset) = (String::new(), 0);
        while offset < offer["length"].as_u64().unwrap() as usize {
            let chunk = transfers.chunk("pc", &ask(offset)).unwrap();
            assert!(chunk.to_string().len() < CHUNK_BYTES + 64);
            // A repeated request returns the same piece.
            assert_eq!(transfers.chunk("pc", &ask(offset)).unwrap(), chunk);
            let data = chunk["data"].as_str().unwrap();
            offset += data.encode_utf16().count();
            text.push_str(data);
        }
        assert_eq!(serde_json::from_str::<Value>(&text).unwrap(), value);
        assert_eq!(transfers.offer("pc", "s", json!(1)), json!(1));
    }
}
