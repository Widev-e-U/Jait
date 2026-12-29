## Design

Extend the existing native registration check with the same profile pause condition used to select refreshes. Run the check inside the existing write transaction before emitting events or saving the cursor. Return the existing unsuccessful persistence result so the caller clears cached evidence.
