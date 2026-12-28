## Why
The browser can send a null origin on pairing decisions, so the gateway rejects legitimate approvals.
## What Changes
Send the origin without revealing the pairing link in the referrer.
## Impact
Only the web pairing request helper and its tests change.
