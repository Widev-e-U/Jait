# Enforce temporary Chat retention in the Rust gateway

## Why

Decision 12 allows a user to use Jait without retaining the conversation or new memories. The current native turn writes messages, replay events, recovery state and tool evidence. The archive and delete operations change session status.

## What changes

- Give an authenticated owner a temporary conversation whose contents last for the live session.
- Use the existing owner, project and consent checks for temporary turns and operations.
- Default to authorized read-only memory and apply the owner's explicit context limits in request assembly and native reads.
- Discard temporary conversation state on owner end or gateway restart. Check history, memories and saved evidence after both paths.

## Impact

Session admission, turn storage, replay and native context readers need a coordinated boundary. The owner sees the gateway and provider retention policies separately.
