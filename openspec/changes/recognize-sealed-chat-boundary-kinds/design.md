## Context

The JavaScript supervisor seals the highest event in the Rust chat namespace. The Rust importer already requires the saved owner, a positive log position, and an object payload.

## Decisions

Require a recognized stored event kind in the same SQL lookup as the existing boundary checks. Message, stream, and terminal receipt are the three kinds emitted by the current and reviewed historical code. If a newer writer introduces another kind at the boundary, an older importer needs support for it before proceeding.

Leave native-event detection outside the boundary check conservative so an unfamiliar event cannot cause a session to be classified as TypeScript-authored.

## Verification

Run the offline JavaScript supervisor against a synthetic database and run the existing Rust binary import fixture against all three recognized kinds and one unrecognized kind.
