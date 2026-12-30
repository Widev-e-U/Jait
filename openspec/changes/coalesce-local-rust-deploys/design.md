## Decisions
Use a checkout-local Linux advisory lock and atomic run records. Keep the existing publisher lock, Cargo queue and verification gates. Delay snapshotting while Rust admission is busy. Close pending admission before copying. Compare the checkout digest to the verified snapshot for later requests. Serialize changed requests so the next leader snapshots the latest checkout. Never reuse completed runs for new requests.

## Risks
A killed leader must not leave a successful result. Bound waits and preserve foreign publisher locks. No database or API changes.
