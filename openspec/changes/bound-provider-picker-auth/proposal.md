## Why
The gateway starts checking sign-in when a provider list first opens, then discards even immediate answers for that request. The original offline provider case sees an unknown state for both a signed-in and a signed-out provider.

## What changes
Allow the provider list to include a fast result from the existing background check. Limit the wait across each batch, preserve the current response when a check is still pending, and keep explicit status reads, ownership checks and the shared availability snapshot separate.
