## Decision

Wrap the export handler so authentication and database failures receive the same cache policy as successful downloads. Route HEAD through the same authenticated export query as GET. Axum suppresses the response body. Keep list and mutation routes separate.
