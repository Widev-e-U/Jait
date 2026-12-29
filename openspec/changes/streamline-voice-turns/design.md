## Approach

Use semantic turn detection with high eagerness when an installation has no
timing override. This lets the model decide when speech is complete. Keep the
existing automatic reply and interruption flags. Retain the compatibility paths
for explicit user and operator settings, including manual audio submission.

Leave legacy timing keys out of the web form so saving a voice or editing
dictation copies them unchanged. Leave the existing model, voice and wake word
controls alone. The Rust first-turn instruction should agree with the
TypeScript one. A wake word addresses the speaker and the response should
begin with the request.

## Boundaries

Firmware handles early audio capture. The gateway handles when to reply.
This change does not modify sign-in, device access, tool permissions or
network policy. Deploying a shared gateway remains a separate operation.
