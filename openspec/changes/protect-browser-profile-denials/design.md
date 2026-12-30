## Context
The owner check returns before the normal profile response helper.

## Decisions
Share a response decorator with the JSON helper so the original status, headers and body survive. Keep the existing owner and origin checks ahead of profile access.

## Risks
Changing shared authentication could affect other endpoints. Apply the decorator locally and verify the denial and signed-in paths.
