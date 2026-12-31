## Design

Start with a valid owned target and approve its replacement once. Hold the document lock and poll the approval until it queues. Insert a conflicting owner field before the escaped original key in the raw saved bytes. Check that ordinary decoding still yields the approved value. After admission the strict decoder must reject the document, preserve its bytes and release the lock. Use the existing unchanged replacement as a positive control.

Run the TypeScript loader offline with the same key ordering. No live configuration, discovery or network access is needed.
