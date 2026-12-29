## Why

Node sign-in currently accepts the last credential when a gateway response repeats the access token field. Rejecting that ambiguous response keeps node admission from depending on which field a JSON decoder selects.

## What changes

Reject ambiguous sign-in credentials with the existing invalid-token diagnostic. Preserve valid sign-in responses, including responses with unrelated metadata.
