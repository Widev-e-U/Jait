//! Matrix annotation events and redactions for the authenticated Messenger session.
use super::{
    LoadedRoom, MAX_TIMELINE_EVENTS, NativeMessengerService, PersistedSession, ReplyTargets,
    parse_timeline_events, plaintext_room,
};
use crate::services::messenger_service::ReactionIndex;
use ruma::{
    EventId, RoomId,
    api::{
        IncomingResponseExt, OutgoingRequestExt, SupportedVersions,
        auth_scheme::SendAccessToken,
        client::{message::send_message_event::v3 as send, redact::redact_event::v3 as redact},
    },
    events::{reaction::ReactionEventContent, relation::Annotation},
};
use serde_json::json;
use std::{borrow::Cow, sync::LazyLock};
use uuid::Uuid;

pub(super) struct MessageRelations<'a> {
    pub replies: ReplyTargets<'a>,
    pub reactions: ReactionIndex<'a>,
}

impl LoadedRoom {
    pub(super) fn message_relations(&self, user: &str) -> MessageRelations<'_> {
        let mut reactions = ReactionIndex::default();
        for event in &self.events {
            if let Some(content) = &event.reaction
                && !self.redacted_event_ids.contains(&event.id)
            {
                let annotation = &content.relates_to;
                reactions.add(
                    annotation.event_id.as_str(),
                    &annotation.key,
                    &event.sender,
                    event.sender == user,
                );
            }
        }
        MessageRelations {
            replies: self.reply_targets(),
            reactions,
        }
    }
}

// Keep the existing v3 endpoint contract and the gateway's bounded HTTP client.
static VERSIONS: LazyLock<SupportedVersions> =
    LazyLock::new(|| SupportedVersions::from_parts(&["v1.1".to_owned()], &Default::default()));

fn target_room(
    session: &PersistedSession,
    generation: Uuid,
    membership: u64,
    room_id: &str,
    target: &str,
) -> Result<usize, ()> {
    if session.membership_revision != membership
        || session.sync_readiness != super::SyncReadiness::Ready
    {
        return Err(());
    }
    let index = plaintext_room(session, generation, room_id).ok_or(())?;
    let room = &session.rooms[index];
    if room.redacted_event_ids.contains(target)
        || !room.events.iter().any(|e| {
            e.id == target
                && e.replaces.is_none()
                && e.is_timeline_message()
                && e.event_type.as_deref() != Some("m.room.encrypted")
        })
    {
        return Err(());
    }
    Ok(index)
}

impl NativeMessengerService {
    async fn annotation_request(
        &self,
        request: axum::http::Request<Vec<u8>>,
        remove: bool,
    ) -> Result<String, ()> {
        let mut response = self
            .http
            .execute(request.try_into().map_err(|_| ())?)
            .await
            .map_err(|_| ())?;
        let status = response.status();
        if !status.is_success() {
            return Err(());
        }
        let mut bytes = Vec::new();
        while let Some(chunk) = response.chunk().await.map_err(|_| ())? {
            if bytes.len().saturating_add(chunk.len()) > 64 * 1024 {
                return Err(());
            }
            bytes.extend_from_slice(&chunk);
        }
        let http = axum::http::Response::builder()
            .status(status)
            .body(bytes.as_slice())
            .map_err(|_| ())?;
        let id = if remove {
            redact::Response::try_from_http_response(http)
                .map_err(|_| ())?
                .event_id
        } else {
            send::Response::try_from_http_response(http)
                .map_err(|_| ())?
                .event_id
        };
        Ok(id.to_string())
    }

    pub(super) async fn toggle_reaction(
        &self,
        owner: &str,
        room_id: &str,
        target: &str,
        key: &str,
    ) -> Result<Option<String>, ()> {
        // Serialize toggles with each other and membership changes. Never hold
        // the sessions mutex across a homeserver request.
        let (generation, _command) = self.lock_command(owner).await?;
        let (server, token, own, membership) = {
            let sessions = self.sessions.lock().unwrap_or_else(|e| e.into_inner());
            let session = sessions.get(owner).ok_or(())?;
            let membership = session.membership_revision;
            let room =
                &session.rooms[target_room(session, generation, membership, room_id, target)?];
            let own = room
                .events
                .iter()
                .filter(|e| {
                    e.sender == session.user_id
                        && !room.redacted_event_ids.contains(&e.id)
                        && e.reaction.as_ref().is_some_and(|r| {
                            r.relates_to.event_id.as_str() == target && r.relates_to.key == key
                        })
                })
                .map(|e| e.id.clone())
                .collect::<Vec<_>>();
            (
                session.homeserver.clone(),
                session.access_token.clone(),
                own,
                membership,
            )
        };
        let room = RoomId::parse(room_id).map_err(|_| ())?;
        let auth = || SendAccessToken::Always(&token);
        if !own.is_empty() {
            // A user can have duplicates from different devices. Keep each
            // successful redaction even if a later request fails.
            for id in own {
                {
                    let sessions = self.sessions.lock().unwrap_or_else(|e| e.into_inner());
                    let session = sessions.get(owner).ok_or(())?;
                    let index = target_room(session, generation, membership, room_id, target)?;
                    if session.rooms[index].redacted_event_ids.contains(&id) {
                        continue;
                    }
                }
                let request = redact::Request::new(
                    room.clone(),
                    EventId::parse(&id).map_err(|_| ())?,
                    Uuid::new_v4().to_string().into(),
                )
                .try_into_http_request(&server, auth(), Cow::Borrowed(&VERSIONS))
                .map_err(|_| ())?;
                self.annotation_request(request, true).await?;
                let mut sessions = self.sessions.lock().unwrap_or_else(|e| e.into_inner());
                let session = sessions.get_mut(owner).ok_or(())?;
                let index = target_room(session, generation, membership, room_id, target)?;
                let room = &mut session.rooms[index];
                room.events.retain(|e| e.id != id);
                room.redacted_event_ids.insert(id);
                self.session_updated(session);
            }
            return Ok(None);
        }
        let content = ReactionEventContent::new(Annotation::new(
            EventId::parse(target).map_err(|_| ())?,
            key.to_owned(),
        ));
        let request = send::Request::new(room, Uuid::new_v4().to_string().into(), &content)
            .map_err(|_| ())?
            .try_into_http_request(&server, auth(), Cow::Borrowed(&VERSIONS))
            .map_err(|_| ())?;
        let id = self.annotation_request(request, false).await?;
        let mut sessions = self.sessions.lock().unwrap_or_else(|e| e.into_inner());
        let session = sessions.get_mut(owner).ok_or(())?;
        let index = target_room(session, generation, membership, room_id, target)?;
        let room = &mut session.rooms[index];
        // Sync or a redaction may beat the acknowledgement.
        if !room.redacted_event_ids.contains(&id) && !room.events.iter().any(|e| e.id == id) {
            let event = json!({"type":"m.reaction", "event_id":id, "sender":session.user_id,
                "origin_server_ts":chrono::Utc::now().timestamp_millis(), "content":content});
            room.events.extend(parse_timeline_events([&event], None).0);
            if room.events.len() > MAX_TIMELINE_EVENTS {
                room.events.drain(..room.events.len() - MAX_TIMELINE_EVENTS);
            }
            self.session_updated(session);
        }
        Ok(Some(id))
    }
}

#[cfg(test)]
mod tests {
    use super::super::{SyncReadiness, merge_rooms};
    use super::*;
    use serde_json::Value;
    use std::sync::{Arc, Weak};
    use tokio::sync::Notify;

    fn session(homeserver: &str, events: &[Value]) -> PersistedSession {
        let mut session: PersistedSession = serde_json::from_value(json!({
            "owner_id":"owner", "homeserver":homeserver, "user_id":"@me:local", "device_id":"TEST", "access_token":"fixture",
            "rooms":[{"id":"!room:local","joined":true,"encrypted":false,"name":"Room"}]
        })).unwrap();
        let room = &mut session.rooms[0];
        (room.events, room.redacted_event_ids) = parse_timeline_events(events, None);
        session.sync_readiness = SyncReadiness::Ready;
        session
    }

    fn message() -> Value {
        json!({"type":"m.room.message", "event_id":"$message", "sender":"@peer:local", "content":{"msgtype":"m.text","body":"hello"}})
    }

    fn reaction(id: &str, sender: &str, key: &str) -> Value {
        json!({"type":"m.reaction", "event_id":id,"sender":sender,
            "content":{"m.relates_to":{"rel_type":"m.annotation","event_id":"$message","key":key}}})
    }

    #[test]
    fn sync_groups_distinct_senders_in_order_and_keeps_redactions_across_restart() {
        let dup = reaction("$two", "@peer:local", "👍");
        let mut invalid = reaction("$bad", "@peer:local", "ignored");
        invalid["content"]["m.relates_to"]["rel_type"] = json!("m.reference");
        let mut session = session(
            "http://localhost",
            &[
                message(),
                reaction("$one", "@peer:local", "👍"),
                dup.clone(),
                reaction("$three", "@me:local", "👍"),
                reaction("$four", "@me:local", "❤️"),
                invalid,
                json!({"type":"m.room.redaction","redacts":"$one"}),
            ],
        );
        let project = |session: &PersistedSession| {
            let relations = session.rooms[0].message_relations(&session.user_id);
            json!(relations.reactions.get("$message"))
        };
        assert_eq!(
            project(&session),
            json!([
                {"key":"👍","count":2,"senders":["@peer:local","@me:local"],"own":true},
                {"key":"❤️","count":1,"senders":["@me:local"],"own":true}
            ])
        );
        let mut page = session.rooms[0].clone();
        let mut removed = reaction("$four", "@me:local", "❤️");
        removed["unsigned"]["redacted_because"] = json!({});
        (page.events, page.redacted_event_ids) = parse_timeline_events(
            &[
                dup,
                removed,
                json!({"type":"m.room.redaction","content":{"redacts":"$three"}}),
            ],
            None,
        );
        let previous = session.rooms.clone();
        merge_rooms(&mut session.rooms, vec![page], true);
        let mut restarted: PersistedSession = serde_json::from_value(json!(session)).unwrap();
        merge_rooms(&mut restarted.rooms, previous, true);
        assert_eq!(
            project(&restarted),
            json!([{"key":"👍","count":1,"senders":["@peer:local"],"own":false}])
        );
    }

    #[tokio::test]
    async fn stale_matrix_acknowledgement_cannot_repopulate_a_rejoined_room() {
        let requested = Arc::new(Notify::new());
        let release = Arc::new(Notify::new());
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let homeserver = format!("http://{}", listener.local_addr().unwrap());
        let server = {
            let requested = requested.clone();
            let release = release.clone();
            let router = axum::Router::new().route(
                "/_matrix/client/v3/rooms/{room}/send/m.reaction/{txn}",
                axum::routing::put(move || async move {
                    requested.notify_one();
                    release.notified().await;
                    axum::Json(json!({"event_id":"$late"}))
                }),
            );
            tokio::spawn(async move { axum::serve(listener, router).await.unwrap() })
        };
        let service = NativeMessengerService::new(
            std::env::temp_dir().join(Uuid::new_v4().to_string()),
            Weak::new(),
        );
        service
            .sessions
            .lock()
            .unwrap()
            .insert("owner".into(), session(&homeserver, &[message()]));
        let rejoin = async {
            tokio::time::timeout(std::time::Duration::from_secs(5), requested.notified())
                .await
                .unwrap();
            service
                .sessions
                .lock()
                .unwrap()
                .get_mut("owner")
                .unwrap()
                .membership_revision += 1;
            release.notify_one();
        };
        let (result, ()) = tokio::join!(
            service.toggle_reaction("owner", "!room:local", "$message", "👍"),
            rejoin
        );
        server.abort();
        assert!(result.is_err());
        assert_eq!(
            service.sessions.lock().unwrap()["owner"].rooms[0]
                .events
                .len(),
            1
        );
    }
}
