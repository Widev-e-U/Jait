## Decision

Share the export cache policy with the list read handler. Route HEAD through the authenticated GET logic so the status matches and Axum strips the body. Keep POST, PATCH and DELETE on their existing handler.
