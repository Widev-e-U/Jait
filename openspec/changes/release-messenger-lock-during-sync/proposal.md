## Why

A delayed background sync holds the same per-owner lock as leaving a Matrix room. The existing offline test cannot release the old response until leave finishes, so the HTTP client times out. The retired connection applies a delayed joined-room update after the owner has already left.

## What Changes

Allow the command to run while the background request waits for the homeserver. Recheck the live connection and room membership under the command lock before processing the response. Discard a superseded response before any key processing or room changes.

## Impact

Only background Messenger sync ordering changes. Keep initial login, command authorization, the existing HTTP client, storage and recovery limits, and notification scope. No live Matrix account or network is needed.
