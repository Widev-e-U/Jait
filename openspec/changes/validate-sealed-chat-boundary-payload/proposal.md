## Why

Rust uses a sealed chat boundary to distinguish imported history from events that still need replay. A boundary pointing to a malformed event can misclassify that prefix.

## What changes

Require the boundary event to carry a JSON object in addition to the existing session, owner and event checks. Keep valid boundaries and unsealed imports working.
