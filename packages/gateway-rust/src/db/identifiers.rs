use std::{
    sync::Mutex,
    time::{SystemTime, UNIX_EPOCH},
};
use uuid::Uuid;

const COUNTER_MAX: u16 = 0xfff;
const REWIND_TOLERANCE_MS: u64 = 1_000;

/// The process-local timestamp and sequence used for database identifiers.
#[derive(Default)]
pub struct UuidV7Generator {
    last: Option<(u64, u16)>,
}

impl UuidV7Generator {
    /// Accept clock and entropy inputs so sequence boundaries can be reproduced.
    pub fn generate(&mut self, now_ms: u64, mut random: [u8; 16]) -> Uuid {
        let (timestamp, counter) = match self.last {
            Some((last_ms, counter))
                if now_ms <= last_ms && last_ms - now_ms <= REWIND_TOLERANCE_MS =>
            {
                if counter == COUNTER_MAX {
                    (last_ms.saturating_add(1), 0)
                } else {
                    (last_ms, counter + 1)
                }
            }
            _ => (now_ms, u16::from_be_bytes([random[6] & 0x0f, random[7]])),
        };
        self.last = Some((timestamp, counter));
        random[6..8].copy_from_slice(&counter.to_be_bytes());
        uuidv7_from_parts(timestamp, random)
    }
}

static GENERATOR: Mutex<UuidV7Generator> = Mutex::new(UuidV7Generator { last: None });

/// Exact UUIDv7 layout used by the TypeScript gateway, including 48-bit truncation.
pub fn uuidv7_from_parts(timestamp_ms: u64, mut random: [u8; 16]) -> Uuid {
    random[..6].copy_from_slice(&timestamp_ms.to_be_bytes()[2..]);
    random[6] = (random[6] & 0x0f) | 0x70;
    random[8] = (random[8] & 0x3f) | 0x80;
    Uuid::from_bytes(random)
}
fn wall_clock_ms() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap_or_default()
        .as_millis() as u64
}

pub(crate) fn random_uuidv7() -> Uuid {
    uuidv7_from_parts(wall_clock_ms(), *Uuid::new_v4().as_bytes())
}

pub fn uuidv7() -> Uuid {
    let random = *Uuid::new_v4().as_bytes();
    GENERATOR.lock().unwrap().generate(wall_clock_ms(), random)
}
pub fn new_action_id() -> Uuid {
    uuidv7()
}
