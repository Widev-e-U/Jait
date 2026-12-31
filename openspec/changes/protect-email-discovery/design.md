## Context
Discovery currently uses the general email handler. The private read wrapper already covers configuration reads.

## Decisions
Use that wrapper on the discovery route. Verify authentication and validation failures in the mapped ownership test.

## Risks
Valid addresses may trigger a remote lookup. Limit offline comparisons to missing addresses, rejected localhost domains and anonymous requests. Make no claims about provider results.
