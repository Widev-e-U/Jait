## Why
A plain GET proposal can silently discard saved headers and other request settings.
## What Changes
Decline staging a replacement when the matching saved template falls outside the supported plain GET subset.
## Impact
UTCP staged replacement only. Keep the write path disabled.
