## Why
Team room reads advertise an empty JSON body. The gateway rejects them, leaving the sidebar empty and the room inaccessible.

## What Changes
Send the JSON content type only with a request body.

## Impact
The web team chat client changes. Storage and authentication stay unchanged.
