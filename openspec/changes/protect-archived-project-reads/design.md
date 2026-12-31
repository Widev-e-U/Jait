## Decision

Include the exact archived list path in the project response wrapper for GET and HEAD. This covers early authentication failures. Route HEAD through the same list lookup and let the HTTP layer suppress its body. The separate DELETE branch keeps its existing transaction and events.
