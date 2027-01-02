## Why

Store results combine registry data with the gateway's local installation state. The settings pages read skill search results and package lists. A client asking for a skill's headers can reach a panic because the detail handler only accepts GET on its read branch.

## What Changes

Handle HEAD as an authenticated read on the detail route. Apply the shared private, no-store policy to search, skill details and package lists, including authentication and registry failures.

## Impact

Keep existing JSON, status codes, installation state, skill directory permissions, registry origin checks, request cancellation and write operations. No new registry or installation access is needed.
