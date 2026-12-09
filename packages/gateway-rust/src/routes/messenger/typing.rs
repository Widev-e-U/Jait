use serde_json::Value;
use std::time::Duration;
use tokio::time::Instant;

const EXPIRY: Duration = Duration::from_secs(15);
const WHATSAPP_PULSE: Duration = Duration::from_millis(2500);

#[derive(Clone, Debug)]
pub(super) struct RoomTyping {
    pub users: Vec<String>,
    pub expires: Instant,
    started: Instant,
}

impl RoomTyping {
    pub(super) fn update(
        current: &mut Option<Self>,
        users: Vec<String>,
        whatsapp: bool,
        now: Instant,
    ) -> bool {
        if users.is_empty() {
            if let Some(previous) = current
                .as_mut()
                .filter(|previous| whatsapp && now < previous.started + WHATSAPP_PULSE)
            {
                previous.expires = previous.started + WHATSAPP_PULSE;
                return false;
            }
            return current.take().is_some();
        }
        let previous = current.as_ref().filter(|previous| previous.expires > now);
        let changed = previous.is_none_or(|previous| previous.users != users);
        *current = Some(Self {
            users,
            expires: now + EXPIRY,
            started: previous.map_or(now, |previous| previous.started),
        });
        changed
    }
}

pub(super) fn from_sync_room(room: &Value, owner: &str) -> Vec<Vec<String>> {
    room.pointer("/ephemeral/events")
        .and_then(Value::as_array)
        .into_iter()
        .flatten()
        .filter(|event| event["type"] == "m.typing")
        .filter_map(|event| event.pointer("/content/user_ids").and_then(Value::as_array))
        .map(|users| {
            users
                .iter()
                .filter_map(Value::as_str)
                .filter(|id| *id != owner)
                .take(100)
                .map(str::to_owned)
                .collect()
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn typing_ephemeral_events_preserve_valid_updates_in_order() {
        let room = json!({"ephemeral": {"events": [
            {"type": "m.typing", "content": {"user_ids": ["@owner:local", "@bob:local", 9, "@cara:local"]}},
            {"type": "m.typing", "content": {"user_ids": "invalid"}},
            {"type": "m.typing", "content": {"user_ids": ["@owner:local"]}}
        ]}});
        assert_eq!(
            from_sync_room(&room, "@owner:local"),
            vec![vec!["@bob:local", "@cara:local"], vec![]]
        );
    }

    #[test]
    fn typing_refresh_and_whatsapp_stop_use_the_original_pulse() {
        let now = Instant::now();
        let mut state = None;
        let users = vec!["@other:local".into()];
        assert!(RoomTyping::update(&mut state, users.clone(), true, now));
        assert_eq!(state.as_ref().unwrap().expires, now + EXPIRY);
        let refresh = now + Duration::from_secs(1);
        assert!(!RoomTyping::update(&mut state, users, true, refresh));
        assert_eq!(state.as_ref().unwrap().expires, refresh + EXPIRY);
        assert!(!RoomTyping::update(&mut state, vec![], true, refresh));
        assert_eq!(state.as_ref().unwrap().expires, now + WHATSAPP_PULSE);
        assert!(RoomTyping::update(
            &mut state,
            vec![],
            true,
            now + WHATSAPP_PULSE
        ));
        assert!(state.is_none());
    }
}
