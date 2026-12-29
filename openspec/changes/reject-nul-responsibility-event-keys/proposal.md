## Why

Responsibility webhook identifiers can contain an embedded NUL. SQLite length operations then report the prefix, even though the event is stored under the entire identifier.

## What Changes

Reject an event with an embedded NUL in its item or revision before it reaches event storage. Preserve opaque identifiers, credential checks and duplicate handling for valid events.
