## Why

A private agent reply can contain a NUL in a result or checkpoint. SQLite text operations can stop at that character, so a saved result can differ from what a supervising agent sees.

## What Changes

- Reject results and checkpoints containing a NUL before saving any part of the reply.
- Preserve the previous result, checkpoint and revision and use the existing retry path.
