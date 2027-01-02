## Decisions

Check the raw metadata from the existing fresh transaction in the shared owner predicate. Use the existing UTCP decoder that rejects repeated decoded keys at every object depth, then retain the session and project location checks. A second parse on a consent path keeps the ownership rule local to this operation and preserves the common session API. A missing metadata column still uses the normal local check. Any duplicate within one object invalidates the consent input. Identical names in separate objects are allowed.

## Verification

Store raw strings in a disposable database so serialization cannot discard the duplicate fields. Check repeated nodeId and chat fields, escape variants and repeated nested nodeId. Observe the consent stream before any valid approval. Hold the document lock, approve once for a clean chat and change only metadata while the stage waits. Verify admission followed by rejection, release of the lock, no pending approval and identical document bytes. Retain a clean local control.

Compare the shared TypeScript personal chat selector on the same strings offline. This establishes only the selector's outcome. It gives no evidence that a complete legacy request could write a manual.
