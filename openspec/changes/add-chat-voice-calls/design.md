## Context

The header Realtime connection creates a new voice chat on the gateway. A separate connection for each agent would also split history and could bypass room routing. Existing chat sends already handle session creation, provider selection, persona binding and approvals. Room messages identify senders and support addressed deliveries.

## Decisions

- Scope one call to the initiating composer. Keep the existing panel, mute, retry, hangup and mobile minimize behavior. Lock out concurrent microphone users and stop on departure, sign-out or a changed destination.
- Detect speech boundaries on the device. Send only completed speech to the configured chat transcription route. Never type into the draft or forward its attachments. Use the existing chat send path and match the accepted turn before playing a final answer.
- In a room, address named members or the active group through a single room post. Follow new room responses without replaying old history or unrelated messages. Honor the existing recipient limit and exclude paused members. Show how to ask a single person, identify outstanding speakers, and let the caller rephrase an ambiguous name without disconnecting.
- Use device speech synthesis. Assign distinct voices by participant ID where possible with pitch and rate variation on smaller devices. Serialize playback and suspend capture during output. Animate the selected avatar with the globe's phases and respect reduced motion.
- Keep typed controls, gateway permissions, user approval forms and the independent Realtime shortcut unchanged. This needs no new service, credential, API field or database table.

## Risks

Permission requests and network results can outlive a call. Abort outstanding input and ignore stale results. Cancel creation of a first chat and skip additional delivery attempts on hangup. A delivered chat turn can still finish after hangup. Speech services differ between devices, so report unavailable audio and support retry without resubmitting. Test narrow screens, fast replies, delayed permission, failed sends and concurrent activity in rooms.
