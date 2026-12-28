## Context

The public Floorplan tool passes its command and string arguments to the scoped Rust query service. The earlier overview change introduced bounded native rendering for plain queries.

This proposal updates the requirement introduced by `port-floorplan-overview`. Apply that proposal to the main specification before archiving this update.

## Decisions

Enable the existing native overview for zero, one or two recognized flag and value pairs. Accept the four documented kinds and decimal limit values. Leave duplicate options, missing values and unfamiliar arguments to the bundled command. Input scope, file limits and output limits apply as in the plain overview.

## Risks

The Node CLI accepts argument patterns outside the documented forms. Verify those cases against the bundled command and preserve its argument list on fallback.
