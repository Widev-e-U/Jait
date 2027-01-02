## Decisions

Keep the Axum routes and use the shared private read policy. Dispatch the collection's read and start handlers by method. Preserve body parsing and the existing status and JSON for normal reads. Axum drops the body on HEAD.

## Verification

Record the retired handlers offline using signed fixture accounts and an in-memory service with a counter for each operation. In an isolated gateway, seed only a completed synthetic result and leave the scope table empty. Exercise history and detail as the owner, a second user and an anonymous client. Check the headers, bodies and stored rows. Use a nonexistent scope identifier to distinguish a header read from a start request. Keep the existing action controls. No network target or actual assessment is part of this fixture.
