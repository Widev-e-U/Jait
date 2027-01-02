## Decision

Extract the existing joined-members request. Reject missing or malformed membership data or a missing sender profile. Use the same validation for the fresh lookup before device discovery. Never use a pre-upload roster to decide which devices receive keys. Do not move key sharing ahead of a successful upload.

Require the original owner session, joined room and encryption mode after asynchronous checks. Keep the existing command and device serialization, attachment size and URI validation, metadata protection, and generic failure response. Test using synthetic owners and an in-process homeserver. The original binary must continue to reject the unavailable encrypted room without an upload and allow plain uploads. Existing encrypted round trips and share-once assertions must pass.
