## Decisions

Extend the project read response wrapper to the members suffix so authentication failures and timeouts also receive cache controls. Use the same accessible-project lookup for GET and HEAD. Leave body suppression to the HTTP layer.

## Risks and verification

Restrict the read branch to GET and HEAD. Exercise owner and member listings, anonymous requests, outsiders and revoked membership in the existing isolated binary fixture. Keep its membership mutation assertions.
