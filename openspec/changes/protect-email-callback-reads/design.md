## Context
Email and Teams share the redirect URL. Only email uses the HTML renderer.

## Decisions
Set the header in the HTML renderer so success and failure use one policy. Keep origin validation and one-time state consumption intact.

## Risks
A route-wide override could change Teams headers. Check the exact text response separately. Exercise failure paths offline without exchanging live codes.
