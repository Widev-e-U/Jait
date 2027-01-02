use crate::{
    contracts::bounded_json::Utf16Text,
    services::messenger_service::{js_string, matrix_bridge_labels},
    text::js_trim,
};
use icu_collator::{Collator, options::CollatorOptions};
use serde::{Deserialize, Serialize};
use serde_json::Value;

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub(super) struct RoomArtworkState {
    #[serde(default)]
    explicit_avatar: Option<RoomAvatar>,
    members: Vec<Member>,
    bridges: Vec<Bridge>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    text_events: Vec<RoomTextEvent>,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
enum RoomAvatar {
    Cleared,
    Mxc(String),
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub(super) struct Member {
    pub(super) id: String,
    joined: bool,
    invited: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub(super) display_name: Option<String>,
    pub(super) avatar: Option<String>,
}

impl Member {
    pub(super) fn name(&self) -> &str {
        self.display_name
            .as_deref()
            .map(js_trim)
            .filter(|name| !name.is_empty())
            .unwrap_or(&self.id)
    }
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
struct RoomTextEvent {
    kind: RoomTextKind,
    key: String,
    value: Option<String>,
}

#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
enum RoomTextKind {
    Name,
    Topic,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
struct Bridge {
    kind: String,
    key: String,
    user_id: Option<String>,
    teams: bool,
    #[serde(default)]
    whatsapp: bool,
    // Older caches kept the bot ID for display but not who published it.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    published_by_bot: Option<bool>,
    avatar: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    labels: Option<BridgeLabels>,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
struct BridgeLabels {
    service: Vec<u16>,
    network: Vec<u16>,
}

impl BridgeLabels {
    fn new(service: &str, network: &str) -> Self {
        Self {
            service: service.encode_utf16().take(80).collect(),
            network: network.encode_utf16().take(120).collect(),
        }
    }
}

#[derive(Clone, Debug, PartialEq)]
pub(super) struct AvatarMember {
    pub id: String,
    pub avatar: Option<String>,
}

impl RoomArtworkState {
    pub(super) fn from_sync_room(room: &Value, joined: bool) -> Self {
        let mut state = Self::default();
        let events = |pointer| {
            room.pointer(pointer)
                .and_then(Value::as_array)
                .into_iter()
                .flatten()
        };
        let state_path = if joined {
            "/state/events"
        } else {
            "/invite_state/events"
        };
        let timeline = joined
            .then(|| events("/timeline/events"))
            .into_iter()
            .flatten();
        for event in events(state_path).chain(timeline) {
            let (Some(kind), Some(key)) = (
                event.get("type").and_then(Value::as_str),
                event.get("state_key").and_then(Value::as_str),
            ) else {
                continue;
            };
            let content = &event["content"];
            match kind {
                "m.room.avatar" if joined && key.is_empty() => {
                    state.explicit_avatar =
                        Some(mxc(content.get("url")).map_or(RoomAvatar::Cleared, RoomAvatar::Mxc));
                }
                "m.room.name" => {
                    state.upsert_text(RoomTextEvent {
                        kind: RoomTextKind::Name,
                        key: key.to_owned(),
                        value: content
                            .get("name")
                            .filter(|name| !name.is_null())
                            .map(js_string),
                    });
                }
                "m.room.topic" => {
                    state.upsert_text(RoomTextEvent {
                        kind: RoomTextKind::Topic,
                        key: key.to_owned(),
                        value: content["topic"].as_str().map(str::to_owned),
                    });
                }
                "m.room.member" => {
                    let membership = content.get("membership").and_then(Value::as_str);
                    state.upsert_member(Member {
                        id: key.to_owned(),
                        joined: membership == Some("join"),
                        invited: membership == Some("invite"),
                        display_name: content
                            .get("displayname")
                            .filter(|name| !name.is_null())
                            .map(js_string),
                        avatar: mxc(content.get("avatar_url")),
                    });
                }
                "m.bridge" | "uk.half-shot.bridge" => {
                    let (service, network) = matrix_bridge_labels(Some(content));
                    state.upsert_bridge(Bridge {
                        kind: kind.to_owned(),
                        key: key.to_owned(),
                        user_id: content
                            .get("bridgebot")
                            .and_then(Value::as_str)
                            .map(str::to_owned),
                        teams: is_teams_protocol(&content["protocol"]),
                        whatsapp: is_whatsapp_protocol(&content["protocol"]),
                        published_by_bot: Some(
                            joined
                                && content["bridgebot"].is_string()
                                && event["sender"] == content["bridgebot"]
                                && content["protocol"]["id"].as_str().is_some_and(|id| {
                                    id.eq_ignore_ascii_case("whatsapp")
                                        || id.eq_ignore_ascii_case("go.mau.fi/mautrix-whatsapp")
                                }),
                        ),
                        avatar: joined
                            .then(|| mxc(content.pointer("/channel/avatar_url")))
                            .flatten(),
                        labels: Some(BridgeLabels::new(&service, &network)),
                    });
                }
                _ => {}
            }
        }
        state
    }

    pub(super) fn merge(&mut self, update: Self) -> bool {
        if *self == update {
            return false;
        }
        let mut changed = false;
        if update.explicit_avatar.is_some() && self.explicit_avatar != update.explicit_avatar {
            self.explicit_avatar = update.explicit_avatar;
            changed = true;
        }
        for member in update.members {
            changed |= self.upsert_member(member);
        }
        for bridge in update.bridges {
            changed |= self.upsert_bridge(bridge);
        }
        for event in update.text_events {
            changed |= self.upsert_text(event);
        }
        changed
    }

    pub(super) fn room_name(
        &self,
        room_id: &str,
        legacy_name: &str,
        user: &str,
        peer: Option<&Member>,
    ) -> Utf16Text {
        let explicit = match self
            .text_events
            .iter()
            .find(|event| event.kind == RoomTextKind::Name)
        {
            Some(event) => event.value.as_deref(),
            None if legacy_name != room_id => Some(legacy_name),
            None => None,
        };
        let name = explicit
            .map(js_trim)
            .filter(|name| !name.is_empty())
            .or_else(|| peer.map(Member::name))
            .or_else(|| {
                self.members
                    .iter()
                    .find(|member| member.id != user)
                    .and_then(|member| member.display_name.as_deref())
                    .map(js_trim)
                    .filter(|name| !name.is_empty())
            })
            .unwrap_or(room_id);
        let is_uuid = |value: &str| value.len() == 36 && uuid::Uuid::parse_str(value).is_ok();
        let name = peer
            .filter(|peer| is_uuid(name) && peer.name() != peer.id && !is_uuid(peer.name()))
            .map_or(name, Member::name);
        Utf16Text(name.encode_utf16().take(512).collect())
    }

    pub(super) fn room_topic(&self) -> Option<Utf16Text> {
        self.text_events
            .iter()
            .find(|event| event.kind == RoomTextKind::Topic)
            .and_then(|event| event.value.as_deref())
            .map(|topic| Utf16Text(topic.encode_utf16().take(512).collect()))
    }

    fn upsert_text(&mut self, update: RoomTextEvent) -> bool {
        if let Some(current) = self
            .text_events
            .iter_mut()
            .find(|event| event.kind == update.kind && event.key == update.key)
        {
            if *current == update {
                return false;
            }
            *current = update;
        } else {
            self.text_events.push(update);
        }
        true
    }

    pub(super) fn is_joined_pair_with(&self, user: &str) -> bool {
        let mut joined = self.members.iter().filter(|member| member.joined);
        let (Some(first), Some(second)) = (joined.next(), joined.next()) else {
            return false;
        };
        joined.next().is_none() && (first.id == user || second.id == user)
    }

    pub(super) fn room_avatar<'a>(
        &'a self,
        legacy: Option<&'a str>,
        user: &str,
        counterpart: Option<&str>,
    ) -> Option<&'a str> {
        let explicit = match &self.explicit_avatar {
            Some(RoomAvatar::Mxc(url)) => Some(url.as_str()),
            Some(RoomAvatar::Cleared) => None,
            None => legacy.filter(|url| url.starts_with("mxc://")),
        };
        explicit
            .or_else(|| {
                self.bridges
                    .first()
                    .and_then(|bridge| bridge.avatar.as_deref())
            })
            .or_else(|| {
                self.peer(user, counterpart)
                    .and_then(|peer| peer.avatar.as_deref())
            })
    }

    pub(super) fn bridge_labels(&self) -> (Utf16Text, Utf16Text) {
        let labels = self
            .bridges
            .first()
            .and_then(|bridge| bridge.labels.clone())
            .unwrap_or_else(|| {
                let service = match self.bridges.first() {
                    Some(bridge) if bridge.teams => "Teams",
                    Some(bridge) if bridge.whatsapp => "WhatsApp",
                    _ => "Matrix",
                };
                BridgeLabels::new(service, "")
            });
        (Utf16Text(labels.service), Utf16Text(labels.network))
    }

    pub(super) fn is_whatsapp_bridge(&self) -> bool {
        self.bridges.first().is_some_and(|bridge| bridge.whatsapp)
    }

    pub(super) fn has_member_or_bridge_state(&self) -> bool {
        !self.members.is_empty() || !self.bridges.is_empty()
    }

    pub(super) fn needs_bridge_state(&self) -> bool {
        self.bridges
            .iter()
            .any(|b| b.whatsapp && b.published_by_bot.is_none())
    }

    /// Mautrix sends room keys as the bot and messages as individual contacts.
    /// Only joined members on the bot's server can be its local bridge users.
    pub(super) fn whatsapp_key_owner(&self, sender: &str) -> Option<&str> {
        let bridge = self.bridges.first()?;
        if !bridge.whatsapp || bridge.published_by_bot != Some(true) {
            return None;
        }
        let bot = bridge.user_id.as_deref()?;
        let joined = |id: &str| self.members.iter().any(|m| m.joined && m.id == id);
        if sender == bot
            || !super::is_valid_matrix_user_id(sender)
            || !super::is_valid_matrix_user_id(bot)
            || sender.split_once(':')?.1 != bot.split_once(':')?.1
            || !joined(bot)
            || !joined(sender)
        {
            return None;
        }
        Some(bot)
    }

    pub(super) fn member_display_name(&self, user: &str) -> Option<&str> {
        self.members
            .iter()
            .find(|member| member.id == user)
            .and_then(|member| member.display_name.as_deref())
    }

    pub(super) fn member_avatar(&self, user: &str) -> Option<Option<&str>> {
        self.members
            .iter()
            .find(|member| member.id == user)
            .map(|member| member.avatar.as_deref())
    }

    pub(super) fn teams_group_members(
        &self,
        user: &str,
        counterpart: Option<&str>,
    ) -> Vec<AvatarMember> {
        if !self.bridges.first().is_some_and(|bridge| bridge.teams)
            || self.peer(user, counterpart).is_some()
        {
            return Vec::new();
        }
        let mut candidates: Vec<_> = self
            .members
            .iter()
            .filter(|member| {
                member.joined
                    && member.id.starts_with('@')
                    && member.id != user
                    && !is_bot(&member.id)
                    && !self
                        .bridges
                        .iter()
                        .any(|bridge| bridge.user_id.as_deref() == Some(&member.id))
            })
            .collect();
        let collator = Collator::try_new(Default::default(), CollatorOptions::default())
            .expect("compiled collation data");
        candidates.sort_by(|a, b| {
            b.avatar
                .is_some()
                .cmp(&a.avatar.is_some())
                .then_with(|| collator.compare(&a.id, &b.id))
        });
        candidates
            .into_iter()
            .take(4)
            .map(|member| AvatarMember {
                id: member.id.clone(),
                avatar: member.avatar.clone(),
            })
            .collect()
    }

    pub(super) fn peer(&self, user: &str, counterpart: Option<&str>) -> Option<&Member> {
        let bridge_bot = self
            .bridges
            .first()
            .and_then(|bridge| bridge.user_id.as_deref());
        let mut others = self.members.iter().filter(|member| {
            !member.id.is_empty()
                && member.id != user
                && Some(member.id.as_str()) != bridge_bot
                && !is_bot(&member.id)
                && (member.joined || member.invited)
        });
        if let Some(counterpart) = counterpart.filter(|id| !id.is_empty()) {
            return others.find(|member| member.id == counterpart);
        }
        let first = others.next()?;
        others.next().is_none().then_some(first)
    }

    fn upsert_member(&mut self, update: Member) -> bool {
        if let Some(current) = self
            .members
            .iter_mut()
            .find(|member| member.id == update.id)
        {
            if *current == update {
                return false;
            }
            *current = update;
        } else {
            self.members.push(update);
        }
        true
    }

    fn upsert_bridge(&mut self, update: Bridge) -> bool {
        if let Some(current) = self
            .bridges
            .iter_mut()
            .find(|bridge| bridge.kind == update.kind && bridge.key == update.key)
        {
            if *current == update {
                return false;
            }
            *current = update;
        } else {
            self.bridges.push(update);
        }
        true
    }
}

fn mxc(value: Option<&Value>) -> Option<String> {
    value?
        .as_str()
        .filter(|url| url.starts_with("mxc://"))
        .map(str::to_owned)
}

fn is_whatsapp_protocol(protocol: &Value) -> bool {
    match protocol["id"]
        .as_str()
        .unwrap_or_default()
        .to_ascii_lowercase()
        .as_str()
    {
        "whatsapp" | "go.mau.fi/mautrix-whatsapp" => true,
        "telegram"
        | "signal"
        | "discord"
        | "slack"
        | "msteams"
        | "teams"
        | "microsoft-teams"
        | "go.mau.fi/mautrix-teams" => false,
        _ => protocol["displayname"]
            .as_str()
            .is_some_and(|name| name.eq_ignore_ascii_case("whatsapp")),
    }
}

fn is_teams_protocol(protocol: &Value) -> bool {
    match protocol
        .get("id")
        .and_then(Value::as_str)
        .unwrap_or_default()
        .to_ascii_lowercase()
        .as_str()
    {
        "msteams" | "teams" | "microsoft-teams" | "go.mau.fi/mautrix-teams" => true,
        "whatsapp" | "telegram" | "signal" | "discord" | "slack" => false,
        _ => protocol.get("displayname").and_then(Value::as_str) == Some("Teams"),
    }
}

fn is_bot(id: &str) -> bool {
    let Some((localpart, _)) = id.strip_prefix('@').and_then(|id| id.split_once(':')) else {
        return false;
    };
    let lower = localpart.to_ascii_lowercase();
    lower.ends_with("bot")
        && lower
            .bytes()
            .all(|ch| ch.is_ascii_alphanumeric() || matches!(ch, b'-' | b'_'))
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn room_metadata_retains_state_and_clears_superseded_values() {
        let room_id = "!room:local";
        let own_user = "@me:local";
        let mut state = RoomArtworkState::from_sync_room(
            &serde_json::json!({"state":{"events":[
                {"type":"m.room.member","state_key":"@peer:local","content":{"membership":"join","displayname":" Peer "}},
                {"type":"m.room.name","state_key":"","content":{"name":" Original name "}},
                {"type":"m.room.topic","state_key":"","content":{"topic":"Original topic"}}
            ]}}),
            true,
        );
        assert_eq!(
            state.room_name(room_id, room_id, own_user, state.peer(own_user, None)),
            Utf16Text::from("Original name")
        );
        assert!(!state.merge(RoomArtworkState::default()));
        assert_eq!(state.room_topic(), Some(Utf16Text::from("Original topic")));
        let encoded = serde_json::to_string(&state).unwrap();
        state = serde_json::from_str(&encoded).unwrap();
        assert_eq!(state.room_topic(), Some(Utf16Text::from("Original topic")));
        assert!(state.merge(RoomArtworkState::from_sync_room(
            &serde_json::json!({"timeline":{"events":[
                {"type":"m.room.name","state_key":"","content":{"name":"   "}},
                {"type":"m.room.topic","state_key":"","content":{"topic":5}}
            ]}}),
            true
        )));
        assert_eq!(
            state.room_name(room_id, "Legacy name", own_user, state.peer(own_user, None)),
            Utf16Text::from("Peer")
        );
        assert_eq!(state.room_topic(), None);
    }

    #[test]
    fn bridge_labels_follow_state_order_and_keep_utf16_boundaries() {
        let mut state = RoomArtworkState::from_sync_room(
            &json!({"invite_state": {"events": [
                {"type": "uk.half-shot.bridge", "state_key": "first", "content": {
                    "protocol": {"id": "microsoft-teams", "displayname": "Ignored"},
                    "network": {"displayname": ["test", null, 2]}
                }},
                {"type": "m.bridge", "state_key": "second", "content": {
                    "protocol": {"id": "signal"}
                }}
            ]}}),
            false,
        );
        let (service, network) = state.bridge_labels();
        assert_eq!(String::from_utf16(&service.0).unwrap(), "Teams");
        assert_eq!(String::from_utf16(&network.0).unwrap(), "test,,2");

        let update = RoomArtworkState::from_sync_room(
            &json!({"timeline": {"events": [{
                "type": "uk.half-shot.bridge", "state_key": "first", "content": {
                    "protocol": {"id": "custom", "displayname": format!("{}😀", "s".repeat(79))},
                    "network": {"displayname": format!("{}😀", "n".repeat(119))}
                }
            }]}}),
            true,
        );
        assert!(state.merge(update));
        let (service, network) = state.bridge_labels();
        assert_eq!(service.0.len(), 80);
        assert_eq!(network.0.len(), 120);
        assert_eq!(service.0.last(), Some(&0xd83d));
        assert_eq!(network.0.last(), Some(&0xd83d));
        let persisted = serde_json::to_value(state).unwrap();
        let restored: RoomArtworkState = serde_json::from_value(persisted).unwrap();
        assert_eq!(restored.bridge_labels(), (service, network));
    }
}
