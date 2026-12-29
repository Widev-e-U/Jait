## Context

The ordinary JSON object parser discards all but the last instance of a key. The sharing decision must be unambiguous before the database update.

## Decisions

Use the existing bounded JSON body check on the sharing route. Count decoded top-level sharedWithProject keys. Keep the existing origin, authentication and deleted-account checks, boolean validation, and owner and active project membership conditions on the update.

## Risks

A nested key must not block a valid owner request. Use raw JSON to exercise escaped and identical repeated keys. Check both the saved setting and the member's access before granting access and before revoking it. Rejecting ambiguous input is an intentional difference from TypeScript.
