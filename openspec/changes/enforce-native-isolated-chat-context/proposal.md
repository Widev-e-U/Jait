# Enforce isolated Chat context in the Rust gateway

## Why

Decision 12 lets a user reopen an isolated Chat while keeping its content out of other conversations. The gateway currently authorizes several lookups by conversation owner. A Chat with the same owner can use those readers to find an earlier Chat's messages and tool evidence.

## What changes

- Persist the owner's explicit isolated choice through creation and reopening.
- Keep context taken from other Chat histories and saved Chat memories out of isolated turns.
- Enforce isolation when a different Chat or agent searches history, reads exact tool evidence, inspects status, or tries to copy the history.
- Keep isolated content out of project sharing and derived memory or project skill evidence.

## Impact

The Rust session, history, memory and context assembly paths enforce the choice. The owner can reopen the same Chat and inspect its history under the existing authorization rules. Decision 12 specifies temporary retention separately.
