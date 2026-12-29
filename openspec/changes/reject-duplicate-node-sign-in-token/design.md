## Decision

Decode the bounded sign-in response directly into a typed record with one required string access token. The decoder rejects a repeated token field before any credential can be used. Keep the existing length and character checks and return the same fixed diagnostic for invalid responses.
