# Exact chat tool attempt verification

Strict OpenSpec validation passed before implementation in execution `b0b63ddf-f5a2-4547-9a12-2ff83d9604e0` on terminal `term-01a2bdc3-47ee-7663-9ffb-75554f8bd245`.

The recovered history reference has the message and call identities outside the tool arguments. The mounted trace reads a bounded recent history window and cannot select a retained attempt by either identity. The project worker's current-session restriction is enforced before the trace service receives the request.

The mounted exact lookup uses one SQLite query that binds the chat, authenticated owner and source message. The query reads the tool-call field of that one message. Rust extracts the unique matching call and returns it with its source identifiers and date. The ordinary history branch keeps its existing query and data shape. The exact branch does not select conversation text, reasoning or neighboring calls and performs no execution. A missing, ambiguous or out-of-scope reference yields an unavailable result. The importer puts the exact message and call identifiers in the callable arguments and keeps the existing reference envelope fields.

The reference-contract test compares the existing metadata against the TypeScript reference with two explicit Rust selector additions. The current [matrix review summary](../../../.jait/artifacts/gateway-rust/bible-exact-tool-trace-reviews-xrQWUs.log) has no stale rows. The strict OpenSpec rerun passed. The focused importer and conversation contract batch passed in execution `52d653ff-50ed-4a95-8d9a-c925d69553d5` on terminal `term-01a2bdca-07c6-7ad8-9970-35b74b8a8459`.

The [full batch log](../../../.jait/artifacts/gateway-rust/bible-exact-tool-trace-6ewfdn.log) records all 12 importer tests and all 11 conversation contract tests passing. The retained-attempt test follows the generated reference after its source falls outside recent history. It confirms the earlier failed call and its successful retry remain distinct, checks missing or incomplete references and rejects cross-chat and cross-owner lookups. The contract suite checks the ordinary trace shape, registered selectors and authenticated ownership.
