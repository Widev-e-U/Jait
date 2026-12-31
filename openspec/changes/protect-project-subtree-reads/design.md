## Decision

Use the existing project read wrapper to set Cache-Control even on early denials. Route HEAD through the owner-scoped GET query so a different account cannot infer existence. The HTTP layer suppresses the HEAD body. Keep other methods rejected.
