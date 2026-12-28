## Context
The gateway checks the origin of cookie-authenticated requests.
## Decisions
Use strict-origin with same-origin mode and blocked redirects for all pairing requests. Keep gateway checks unchanged.
## Risks
Origin metadata reaches the same gateway. The path and request ID remain private.
