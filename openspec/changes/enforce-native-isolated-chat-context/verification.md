# Isolated Chat verification

Inspections d103e287-9fa9-426f-abb8-e7dcc5633067 and cabe2016-3940-4459-94df-b4ae247587cb traced the native history and memory readers. The caller binding checks owner and project; another Chat of the same owner can still target that owner's saved history. [Conversation tools](../../../packages/gateway-rust/src/tools/conversation.rs) · [Session search](../../../packages/gateway-rust/src/services/session_search.rs) · [Chat traces](../../../packages/gateway-rust/src/services/chat_traces.rs) · [Chat memory](../../../packages/gateway-rust/src/runtime/chat_memory.rs)

Inspections 0806417a-e508-42ae-88cc-1732fdc1b2f7 and be4dbc2f-be5e-4757-a954-2b1274ade6be traced project publication, history copies, and derived skill evidence. The existing fork copies stored messages and may include a live turn snapshot. Project sharing and derived lookups need the same source check. [Session routes](../../../packages/gateway-rust/src/routes/sessions.rs) · [Fork service](../../../packages/gateway-rust/src/services/sessions.rs) · [Project skill review](../../../packages/gateway-rust/src/runtime/skill_review.rs)

The migration reader applies known revisions in order. Review database access by the rollback candidate before enabling the mode on a deployment that could reopen the same records with an older binary. [Migration reader](../../../packages/gateway-rust/crates/db/src/db/migrations.rs) · [Migration readiness](../define-rust-gateway-product/migration-readiness.md)

Execution `fa5e7516-4b3e-4f54-8b45-154859867348` on terminal `term-01a2c55f-558c-74fb-bd35-032348b343ba` passed strict validation before Rust implementation. Execution `c8aa7f20-5d2b-442f-bb9a-f5d956f4201f` used the gateway's session and message table definitions in SQLite. An isolated row rejected project sharing while an existing shared ordinary row retained its values. A select using the old owner and session predicates still read the isolated message. [Storage comparison](../../../.jait/artifacts/bible-acp-edit-01a2bd25/isolated-chat-storage-and-rollback-comparison.log)

## Applied isolation change

Execution `765dd668-0415-4c76-bfa1-cc644c41e40c` applied the migration, session creation, history and memory readers, status and snapshot checks, and project skill evidence checks. The new tests exercise same-owner history, exact traces, project worker search, derived memory and skill review controls, and the authenticated owner and project member routes. Gateway verification follows.

## Authenticated provider, reopening and project checks

Execution `b1055d70-6be2-437b-afdd-d46e002b47be` on terminal `term-01a2c53b-25cb-7295-acd9-2fa9cda3a695` certified four [authenticated cases](../../../.jait/artifacts/bible-acp-edit-01a2bd25/isolated-chat-authenticated.log) on matching frozen inputs. The isolated Chat used its own saved conversation after a model change and received no earlier Chat or saved-memory content. Another Chat of the same owner received no isolated search results, trace or status. The owner could reopen the Chat. A project member received shared ordinary history and was denied the isolated history. Sharing and forking the isolated Chat were denied. The fresh context and authenticated session route cases passed in the same run.

The first mounted run stopped before executing tests because the test fixture moved a database worker while its history bindings still borrowed it. The fixture now clones the handle when it creates the memory binding.

Inspection `f7d4e1c3-d45c-4dcc-a86c-a4339131b8bb` confirmed that provider preparation binds the context tools to the authorized session. Native history is loaded with that same owner and session before generation, and tool reads consult the isolation flag on each call. [Provider preparation](../../../packages/gateway-rust/src/runtime/chat_settings.rs) · [Native turn admission](../../../packages/gateway-rust/src/routes/chat.rs)

Execution `93a0610a-d28a-4d98-802c-6b650c3f7265` passed the API inventory and native coverage preflight after the isolated change. The authenticated run covers six of the ten affected review rows. Title generation, session creation, session moves and search ordering need their own current cases.

## Mounted context and supplemental route cases

Execution `f673f0ab-9d28-4363-a50c-d769b5c07b49` on terminal `term-01a2c577-617d-70dd-8d7e-5a15ed32e4df` passed 37 mounted cases with unchanged inputs. [Native history and memory](../../../.jait/artifacts/bible-acp-edit-01a2bd25/isolated-corrected-runtime-chat_memory-tests-lib.log) exercised exact evidence, project-restricted agents, owner access and ordinary and fresh history controls. [Skill review](../../../.jait/artifacts/bible-acp-edit-01a2bd25/isolated-corrected-runtime-skill_review-tests-lib.log) denied project skill proposals sourced from an isolated Chat. The reminder ownership and Team Chat controls also passed.

Execution `655869d3-f3df-4343-bbcc-9e96e6c53f81` on terminal `term-01a2c53b-25cb-7295-acd9-2fa9cda3a695` passed the [search ordering regression](../../../.jait/artifacts/bible-acp-edit-01a2bd25/isolated-chat-search-order-review.log) for both indexes on matching inputs. The earlier supplemental run passed the title, create and move cases but failed final certification because the review ledger changed after its snapshot. The current review gate is clean.

Execution `acd67137-1293-4adf-b012-132e96324c50` on terminal `term-01a2c577-617d-70dd-8d7e-5a15ed32e4df` certified the [title, session creation and move cases](../../../.jait/artifacts/bible-acp-edit-01a2bd25/isolated-chat-supplemental-certified.log) with unchanged source and review fingerprints. Execution `951b5b0b-4690-4be4-a449-71eed1c2f069` observed a clean gateway review ledger. The runtime checklist is complete. Older rollback gateways still require the rollout check recorded above.
