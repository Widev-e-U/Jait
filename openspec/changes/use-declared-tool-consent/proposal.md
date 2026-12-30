## Why

A built-in tool available to a supervised worker can require chat approval solely because its declared consent policy is missing from the gateway's separate profile table. This blocks saved-memory searches in standalone threads.

## What Changes

- Use declared built-in consent policies when there is no explicit gateway policy for the tool.
- Declare that saved-memory searches require no approval when the session is permitted to use the tool.

## Impact

Tool registration, gateway consent resolution, and supervised worker execution.
