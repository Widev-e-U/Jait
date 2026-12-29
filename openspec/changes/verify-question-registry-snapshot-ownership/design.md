## Fixture

Use the authenticated gateway's pending-question subscription. Seed the question service with one question owned by the session owner and one without a stored owner. Verify that the Rust snapshot contains the owned identity and that the internal unowned question still resolves through the service. Run the TypeScript control plane with its production pending-question projection and the same session access.
