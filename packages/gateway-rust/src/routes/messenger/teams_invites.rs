use super::is_valid_room_id;
use serde_json::Value;
use std::{
    collections::{HashSet, VecDeque},
    time::{Duration, Instant},
};

pub(super) const JOIN_INTERVAL: Duration = Duration::from_secs(1);
const MAX_BACKOFF_MS: f64 = 60_000.0;
const MAX_ATTEMPTS: u32 = 4;

pub(super) fn from_teams_bot(user_id: &str, events: &[Value]) -> bool {
    let Some((_, domain)) = user_id.split_once(':') else {
        return false;
    };
    let sender = format!("@teamsbot:{domain}");
    events
        .iter()
        .find(|event| {
            event["type"] == "m.room.member"
                && event["state_key"] == user_id
                && event["content"]["membership"] == "invite"
        })
        .is_some_and(|event| event["sender"] == sender)
}

#[derive(Clone, Debug, Default)]
pub(super) struct TeamsInvites {
    pending: VecDeque<(String, u32)>,
    handled: HashSet<String>,
    next_attempt: Option<Instant>,
}

impl TeamsInvites {
    pub(super) fn enqueue(&mut self, room: String) {
        if is_valid_room_id(&room)
            && !self.handled.contains(&room)
            && !self.pending.iter().any(|(queued, _)| queued == &room)
        {
            self.pending.push_back((room, 0));
        }
    }

    pub(super) fn update(&mut self, incoming: Self, is_invited: impl Fn(&str) -> bool) {
        self.retain(&is_invited);
        for (room, _) in incoming.pending {
            if is_invited(&room) {
                self.enqueue(room);
            }
        }
    }

    pub(super) fn retain(&mut self, is_invited: impl Fn(&str) -> bool) {
        self.pending.retain(|(room, _)| is_invited(room));
        self.handled.retain(|room| is_invited(room));
    }

    pub(super) fn mark_joined(&mut self, room: &str) {
        if self.pending.iter().any(|(queued, _)| queued == room) {
            self.pending.retain(|(queued, _)| queued != room);
            self.handled.insert(room.to_owned());
        }
    }

    pub(super) fn due(&self) -> Option<&str> {
        self.pending
            .front()
            .filter(|_| self.next_attempt.is_none_or(|next| Instant::now() >= next))
            .map(|(room, _)| room.as_str())
    }

    pub(super) fn record(&mut self, room: &str, result: JoinResult) {
        let Some(index) = self.pending.iter().position(|(queued, _)| queued == room) else {
            return;
        };
        let delay = match result {
            JoinResult::Joined => {
                self.mark_joined(room);
                JOIN_INTERVAL
            }
            JoinResult::Limited(delay) => delay,
            JoinResult::Failed => {
                let (room, failures) = self.pending.remove(index).expect("located queued invite");
                let attempts = failures + 1;
                if attempts < MAX_ATTEMPTS {
                    self.pending.push_back((room, attempts));
                    JOIN_INTERVAL * 2u32.pow(attempts)
                } else {
                    self.handled.insert(room);
                    JOIN_INTERVAL
                }
            }
        };
        self.next_attempt = Some(Instant::now() + delay);
    }
}

pub(super) enum JoinResult {
    Joined,
    Limited(Duration),
    Failed,
}

impl JoinResult {
    pub(super) async fn from_response(response: Result<reqwest::Response, reqwest::Error>) -> Self {
        let Ok(response) = response else {
            return Self::Failed;
        };
        if response.status().is_success() {
            return Self::Joined;
        }
        let Ok(body) = response.json::<Value>().await else {
            return Self::Failed;
        };
        if body["errcode"] != "M_LIMIT_EXCEEDED" {
            return Self::Failed;
        }
        let reported = body["retry_after_ms"]
            .as_f64()
            .filter(|value| value.is_finite() && *value >= 0.0)
            .unwrap_or(1000.0);
        Self::Limited(Duration::from_secs_f64(
            reported.clamp(1000.0, MAX_BACKOFF_MS) / 1000.0,
        ))
    }
}
