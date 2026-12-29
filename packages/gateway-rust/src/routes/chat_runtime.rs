//! Shared owner-scoped state for the web runtime endpoint and chat controls.
use super::*;
use crate::services::chat_loops::ChatLoopService;

impl ChatRoutes {
    pub(super) async fn snapshot_for_owner(
        &self,
        owner: &str,
        session: &str,
        include_details: bool,
    ) -> Result<Value, Box<Response>> {
        let (who, id) = (owner.to_owned(), session.to_owned());
        let stored = self
            .auth
            .with_database(move |db| {
                let Some(row) = SessionService::new(db).get(&id, Some(&who))?.filter(|s| {
                    s.status.as_deref() == Some("active") && s.user_id.as_deref() == Some(&who)
                }) else {
                    return Ok(None);
                };
                let (queued, used) = chat_queue::read(db, &id)?;
                let queued = chat_queue::without_consumed(queued, &used);
                let loop_state =
                    crate::services::chat_loops::read_chat_loop(row.metadata.as_deref())
                        .map(|state| json!({"status":state.status,"iteration":state.iteration}))
                        .unwrap_or_default();
                let saved = chat_store::latest_turn_state(db, &who, &id)?;
                Ok(Some((saved, queued, loop_state)))
            })
            .await
            .map_err(|_| Box::new(auth::internal_error()))?;
        let Some((saved, queued, loop_state)) = stored else {
            return Err(Box::new(response(
                404,
                json!({"error":"SESSION_NOT_FOUND"}),
            )));
        };
        let started = self
            .active
            .turns
            .lock()
            .unwrap()
            .get(session)
            .filter(|turn| {
                turn.owner == owner
                    && turn.stream_turn_id.is_some()
                    && !turn.cancellation.is_cancelled()
            })
            .map(|turn| turn.started_at.clone());
        let state = if started.is_some() {
            if self
                .consent
                .as_ref()
                .is_some_and(|c| !c.list_pending(Some(session)).is_empty())
            {
                "waiting"
            } else {
                "running"
            }
        } else if saved == Some("started") {
            "interrupted"
        } else if queued.iter().any(|entry| entry["held"] != true) {
            "queued"
        } else {
            saved.unwrap_or("idle")
        };
        let mut runtime = json!({"running":started.is_some(),"startedAt":started,"state":state});
        // Only chat.control includes bounded queue excerpts and loop progress.
        // Never expose the goal, internal prompts, attachments, or loop evidence.
        if include_details {
            let excerpts = queued
                .iter()
                .map(|message| {
                    let content = message["content"].as_str().unwrap_or_default();
                    let units: Vec<u16> = content.encode_utf16().take(200).collect();
                    json!({"id":message["id"],"content":String::from_utf16_lossy(&units)})
                })
                .collect();
            runtime["queued"] = Value::Array(excerpts);
            runtime["loop"] = loop_state;
        }
        Ok(runtime)
    }

    /// The loop may be running between turns. Pause it even when there is no
    /// active controller to cancel, so its next continuation can't restart it.
    pub(super) async fn stop_owned_chat(
        &self,
        owner: &str,
        session: &str,
        send_now: Option<&str>,
        expected: Option<Option<String>>,
    ) -> Result<bool, Box<Response>> {
        let (who, id) = (owner.to_owned(), session.to_owned());
        let runtime = self.loop_runtime();
        let active = self.active.clone();
        let expected_for_pause = expected.clone();
        let promoted = send_now.is_some();
        let stopped = self
            .auth
            .with_database(move |db| {
                let Some(row) = SessionService::new(db).get(&id, Some(&who))?.filter(|s| {
                    s.status.as_deref() == Some("active") && s.user_id.as_deref() == Some(&who)
                }) else {
                    return Ok(None);
                };
                if let Some(binding) = expected_for_pause {
                    let active = active.turns.lock().unwrap();
                    let current = active
                        .get(&id)
                        .filter(|turn| turn.owner == who && !turn.cancellation.is_cancelled())
                        .map(|turn| &turn.control_id);
                    if current != binding.as_ref() {
                        // A promoted message is already durable. A successor may have
                        // started draining it before the pause reached the DB worker.
                        if promoted {
                            return Ok(Some((Ok(()), Some(false))));
                        }
                        return Ok(None);
                    }
                }
                let result = if crate::services::chat_loops::read_chat_loop(row.metadata.as_deref())
                    .is_some_and(|state| state.status == "running")
                {
                    ChatLoopService::new(db, runtime)
                        .control(&id, "pause", Some(&who))
                        .map(|_| ())
                } else {
                    Ok(())
                };
                let active = active.turns.lock().unwrap();
                let turn = active
                    .get(&id)
                    .filter(|turn| turn.owner == who && !turn.cancellation.is_cancelled());
                if let Some(binding) = expected
                    && turn.map(|turn| &turn.control_id) != binding.as_ref()
                {
                    return Ok(Some((result, promoted.then_some(false))));
                }
                // Serialize the durable withdrawal and live signal with recovery claims
                // and first writes, even if the request disconnects or the process restarts.
                chat_store::discard_restart(db, &who, &id)?;
                if let Some(turn) = turn {
                    turn.cancellation.cancel();
                }
                Ok(Some((result, Some(turn.is_some()))))
            })
            .await
            .map_err(|_| Box::new(auth::internal_error()))?;
        let Some((paused, cancelled)) = stopped else {
            return Err(Box::new(response(
                404,
                json!({"error":"SESSION_NOT_FOUND"}),
            )));
        };
        let Some(cancelled) = cancelled else {
            return Err(Box::new(response(
                409,
                json!({"error":"CHAT_TURN_CHANGED"}),
            )));
        };
        // The entry moved but no turn was left to end and drain it.
        if send_now.is_some() && !cancelled {
            self.drain_queued_soon(owner, session)
        }
        if paused.is_err() {
            return Err(Box::new(response(
                409,
                json!({"error":"LOOP_CONFLICT","details":"Could not pause the active loop","cancelled":cancelled}),
            )));
        }
        Ok(cancelled)
    }
}
