# Native chat checkpoint verification

Strict OpenSpec validation passed before the source change in execution `811b5ca5-e282-41d5-a8b5-06b1c03e3649`. Formatting, whitespace checks and strict validation passed after the change in execution `e37faeb0-9a00-4e71-8780-b0007bbc8d34`.

The runtime planner stops before the most recent saved prompt. It budgets the entire retained suffix, the model's system instructions, tool schemas and the proposed summary together. A generated or degraded checkpoint uses the saved prompt ID for replay. Inspection confirmed that the persisted checkpoint contains summary metadata and an owner-bound source anchor. The source rows still carry the original user and assistant messages.

The combined Rust verification ran in execution `e9d5b30e-1dbe-462b-87e7-d286513d9d39` on terminal `term-01a2bdf6-d4af-79d9-9610-bab60dfcf07e`. It includes successful and degraded checkpoint creation, authorized replay, insufficient space, one prior prompt, foreign-owner denial and compatibility with older saved checkpoints.

The first combined run passed 39 of 40 cases. Checkpoint generation returned the expected boundary. The owner replay fixture then failed to find a saved row because it had created a session without the user required by the checkpoint table's foreign key. Seeded the real owner and a second account using the same setup as the existing checkpoint persistence tests. The production save and access checks are exercised unchanged.

The corrected fixture is included in execution `6a290fa8-c67f-45c8-bcf5-d2b2e5094390` alongside the native request resizing checks.

The combined retry reached a compile error in the live request fixture before running tests. Corrected that fixture and started the Rust batch `2b945d63-a51d-4240-80b3-9d84184a8f2e` on terminal `term-01a2be03-3333-7ff6-ab26-b5bc0c76ffd3`.

All 49 Rust scenarios passed in execution `2b945d63-a51d-4240-80b3-9d84184a8f2e` on terminal `term-01a2be03-3333-7ff6-ab26-b5bc0c76ffd3`. The retained log records zero failures. The terminal closed with no captured process exit code, so the next combined run will also record a clean tracked exit.
