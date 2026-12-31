## Why
Saved mailbox details are private. HEAD can reach mailbox setup because the shared dispatcher recognizes only GET as a list request.
## What Changes
Keep GET and HEAD on the read path, prevent storage of their responses and preserve POST validation.
