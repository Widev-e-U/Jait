## Why

Decision 12 calls for relevant, authorized history from the current project to take priority when a conversation resumes earlier work. Native `session.search` ranks matching text and recency across the account. A newer discussion in another project can displace an older decision from the project where the user is working.

## What Changes

- Prefer matching chat messages and linked agent activity from the active chat's accessible project during unscoped native history searches.
- Rank within that project using existing text relevance and recency, then fill available result slots with the remaining matches already allowed by the search.
- Keep the existing behavior for explicit filters, restricted workers and searches without a verified current project.

## Capabilities

### New Capabilities

- `native-session-search-context`: Prefer the current project's authorized matches during native conversation search.

### Modified Capabilities

## Impact

Affects result ordering in the Rust gateway's mounted `session.search` tool. The tool retains its existing filters, limits and result fields. The gateway derives the preference from the authenticated runtime chat.
