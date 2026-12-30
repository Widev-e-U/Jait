## Decision

Use the existing authenticated caller and one-time approval. Hold the configuration lock while saving a target whose owner is absent, null, blank or numeric. Test an initially absent target and an initially owned one. Keep the unchanged owned control and verify lock release and exact file bytes. Compare with the offline TypeScript handler using a stub manager and synthetic configuration.
