Classify errors only when appending the first event of a queued turn. Use fixed labels for transaction guards and SQLite failures. Fall back to an unknown label. Never print the error, SQL, identifiers or message. Keep the existing generic persistence result and propagate failure.

Inspect only the known DatabaseError::Operation worker wrapper. Classify its inner error with the same allowlist as direct errors. Label worker unavailability separately. Keep unknown operation text private.
