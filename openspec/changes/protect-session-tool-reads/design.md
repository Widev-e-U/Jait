## Approach

Wrap the existing handler at the two route registrations. Apply Cache-Control after the handler returns so early errors and owner checks share the policy. Keep Axum HEAD body suppression and existing database filtering.

## Verification

Compare isolated Fastify callbacks with a synthetic service against authenticated and anonymous loopback binary reads. Recheck every affected session review and both private event exclusions. Rollback removes the route wrapper.
