# Native history caller evidence

Inspections `f5908751-c5fa-4e72-8f7c-5293f065bdb4`, `651f926e-4cac-45ea-84f8-161f15ebe901` and `b3e060f7-8758-46fe-ac31-d62f5e60ce76` traced the [search service](../../../packages/gateway-rust/src/services/session_search.rs), [trace service](../../../packages/gateway-rust/src/services/chat_traces.rs) and [tool adapter](../../../packages/gateway-rust/src/tools/conversation.rs). The existing ranking test expects owner matches when the supplied current chat is foreign or absent. Explicit target and trace paths omit caller lookup entirely. Owner filters still apply to targets.

Inspections `3b65cf6c-0306-48ce-ba44-dc5b6454c169`, `8ad9cbed-3996-41b1-a544-3e50d6e52ca5`, `708c2146-9879-45a3-a9f1-d299601567ba` and `afb52254-3b6f-407a-a08d-9b5f838af131` checked ordinary chat settings, interactive dispatch, channel grants, project search and exact trace fixtures. Each production registration has the original execution binding available. The tool adapter currently receives a database worker and owner or same-chat scope without that binding. No access to live account history was needed.

## Preimplementation validation

Execution `a2fa6158-3162-4d35-85ac-2b1e6baefc28` on `term-01a2c15b-5334-7fd4-99d9-f6d896f98190` passed [strict OpenSpec validation](../../../.jait/artifacts/bible-history-01a2bd25/strict.log) before implementation. The [initial source digests](../../../.jait/artifacts/bible-history-01a2bd25/baseline.sha256) cover the registration paths, binding, storage services and adapter.

## Local authority comparison

Executions `f691c26c-4257-4f3f-ad6f-a278c85aa8e3` and `6e8bae87-511f-4840-9121-069ff7f1b930` prepared a [six-file patch](../../../.jait/artifacts/bible-history-01a2bd25/history.patch) outside the running gateway build. The first test harness failed to compile in `1ae1279e-ba61-42a6-a882-673bb0db379b` because it omitted the metadata file and the hex dependency. No assertions ran in that attempt.

Execution `ae0dc36f-7af2-4e8d-8dc2-58072dae1ed5` on `term-01a2c15a-bdcb-7b59-b9c2-8a56ccc1f2f2` passed the [corrected comparison](../../../.jait/artifacts/bible-history-01a2bd25/local.log). The [fixture](../../../.jait/artifacts/bible-history-01a2bd25/local.py) uses a migrated in-memory database, a database worker, the original and proposed adapters, current search and trace sources and extracted local session checks against cached gateway dependencies. It excludes paired dispatch and the outer registry.

The original adapter returned the owned tool attempt after each of seven changes to the caller. A changed path, changed project, archived project, lost project ownership, archived chat, reassigned chat and removed chat each caused the new adapter to reject unfiltered search, explicit search, ordinary traces and exact traces. All 28 failures returned the same generic error. An authorized personal chat continued to recover the same attempt after every change. With access intact, project and personal ranking returned distinct expected results, the restricted caller found its own message and could not read another conversation or its thread.

Inspections `7d65c113-0561-4f82-862b-5b86090f7e9c` and `85d8a616-5529-49fe-916d-ac1604fea305` confirmed that the registry takes the caller ID and owner from the executor and the binding from the trusted mount. The worker starts one transaction for admission and evidence retrieval. The detached adapter used by older ranking fixtures is test-only. The [contract suite](../../../tests/contract/tests/gateway_rust_conversation_tools.rs) compares lower-level formatting, search, ownership and trace flags. The runtime patch still needs application and mounted verification.

## Integration preparation

Execution `2ad8a2dd-802c-457b-9cb5-1edb0010fb11` checked patch applicability and all 19 initial source and test inputs. The history verification uses its own set of inputs. It includes the earlier mounted HTTP usage test to exercise the direct trace route, the project search and exact recovery tests, all scoped memory tests and the paired scope and revocation tests.

Inspections `81ec6099-ff17-4ead-98bc-acda64536ee8` and `7ecc870d-9b36-4097-8f03-0dd745ccdfff` identified a separate Plan Run test change after the wider snapshot was prepared. Execution `011aba55-ecb0-4936-83a2-501a96cca351` used [Node syntax checks](../../../.jait/artifacts/bible-history-01a2bd25/worker-comparison.log) without running either script. The frozen provider fixture contained a literal line break inside a quoted string. The live version escapes it and passed syntax checking. Its isolated Plan Run scenario still requires execution on the corrected source.

## Applied caller checks

Execution `89f78ca2-75b6-4d67-9935-f1e1040a972c` on `term-01a2c15b-5334-7fd4-99d9-f6d896f98190` applied the patch after checking all original files. All six changes matched the prepared code. Rust formatting, whitespace and [19 input checks](../../../.jait/artifacts/bible-history-01a2bd25/applied.sha256) passed.

Inspections `1666a74c-63be-4ea4-adf7-e73793bf875f`, `b595a863-64fe-41b3-99f4-5a8201b6d842` and `54b148ad-b58b-463b-a0f7-46f2be4277e7` checked the applied paths. [Chat settings](../../../packages/gateway-rust/src/runtime/chat_settings.rs) and [direct execution](../../../packages/gateway-rust/src/runtime/tools_mount.rs) bind the admitted local session. [Channel dispatch](../../../packages/gateway-rust/src/runtime/channels_mount.rs) passes that binding or a verified paired grant. The [registry](../../../packages/gateway-rust/src/runtime/chat_tools.rs) retains same-chat restrictions for allowed tool lists, delegated consent and supervised handoffs. The read uses the executor's identity. Both database lookups share a transaction and errors are mapped before rendering. These inspections do not replace mounted execution.

## Paired path inspection

Inspections `eb4e9fd4-5076-47ad-b4b8-e1557ad350d9`, `be71b430-03fe-4d17-b9ff-0711ac6889d7`, `d97cc51a-ae06-41e1-a71b-b5fc093c8509`, `45aa15e4-ec5f-423d-bbb2-9ecf0cf04b1e` and `1f2ed133-6c15-42f3-8c2c-8a3e6f51adf0` followed paired issuance, dispatch and worker checks. A valid descendant path passes containment checks. The resolved grant stores the workspace root and thread directory, so moving a chat between two children can leave the entire grant equal. Local callers already compare the stored chat path. The added paired scenario checks this distinction.

Execution `890849b8-3299-405b-9fc9-cad26942f006` on `term-01a2c15a-bdcb-7b59-b9c2-8a56ccc1f2f2` passed [strict validation of the expanded change](../../../.jait/artifacts/bible-history-01a2bd25/paired-strict.log) before implementation.

## Paired path comparison

Execution `04cd2f61-3855-47e1-a418-38aa16d5fb78` prepared the paired path checks together with the [entry removal patch](../../../.jait/artifacts/bible-removal-01a2bd25/integrated/changes.patch) because both touch the same worker and fixtures. Inspection `78b523b1-c9df-4e02-b518-a308c7563e3e` verified that the provider allowlist still runs first. The admission transaction checks persisted scope and reads the active owned chat path. Dispatch checks cancellation on both sides of that work. The proposed binding compares the optional path again when the database worker reads the chat. The grant's project root, working directory and transport format are unchanged.

The initial standalone harness `56453718-8d64-4b7b-9735-02ceff624d8f` did not compile. Inspections `b8a8b2ca-53a1-4b4a-8b69-461008d871a1` and `d2f2dcf9-e33c-4446-a12b-f72d2239daf8` distinguished the adapter's JSON success field from the registry's boolean field. Only the harness needed the comparison to a JSON boolean.

Execution `3ecfc507-3345-4975-a3c6-7063283e262c` on `term-01a2c15a-bdcb-7b59-b9c2-8a56ccc1f2f2` passed the [paired comparison](../../../.jait/artifacts/bible-removal-01a2bd25/paired.log). The [fixture](../../../.jait/artifacts/bible-removal-01a2bd25/paired-check.py) uses the migrated database worker, scope resolver, team handoff rules and conversation adapter with cached dependencies. After a sibling move the underlying grant remained current. The old binding returned the exact trace. The proposed binding denied search and trace recovery, and a fresh binding could perform both operations. Removing node permission and cancelling a restored grant each denied both operations. This is separate from the pending channel and registry verification.

## Next integrated checks

Execution `7e06a03f-ac06-43f9-b730-5d3df0818428` mapped the 28 pending isolated cases to 77 selected inputs including the corrected Plan Run fixture. Inspection `b68fb4ff-72f7-44b9-95f8-b6e444aadfcc` found a later move of the dependency helpers in the Plan Run agent. Execution `88376a99-d9f9-42ea-bc2b-40aea1da6757` verified that the moved source remained byte-identical. This change still invalidates the previous input digest. Execution `d2f2dcf9-e33c-4446-a12b-f72d2239daf8` checked 30 current focused inputs, the matrix selection and 21 linked documents. Neither the selection nor a passing storage fixture constitutes a mounted result.

## Second admission timeout

Execution `5e217133-dcdb-4904-bb51-312d876aeadc` on `term-01a2c066-39e4-75fd-b5e5-7423527fb7e2` exhausted the 900 second build queue deadline. The [library log](../../../.jait/artifacts/bible-history-01a2bd25/library.log) shows exit 75 before tests. The wrapper also reported a changed Plan Run worker file. Contracts and registry checks never started. Inspections `30daeacc-5ec9-4753-8a73-b0891675c3b3` and `a8ffce00-5808-4566-adc6-2b7fc311d5d1` found a build queue lock, active Cargo work in the main and matrix targets, and all 30 focused and 77 broader inputs unchanged. Leave other builds alone and refresh the named source after integrating the two validated changes.

## Integrated paired path binding

Execution `ef034489-6411-4b74-b127-b52719508ef5` on `term-01a2c066-39e4-75fd-b5e5-7423527fb7e2` applied the [paired and removal patch](../../../.jait/artifacts/bible-removal-01a2bd25/integrated/changes.patch) and checked all [30 selected inputs](../../../.jait/artifacts/bible-removal-01a2bd25/final.sha256). Inspections `88a6f260-9f2f-42a5-a49f-4f5b1dd3303a`, `a728514e-31dc-4a40-8410-00af43ed679b`, `302e8c23-cc76-4e19-bca9-084b4dea5c9b` and `3317df5d-21cb-4a67-a246-abb355c6faed` traced the applied local and paired call sites. Direct and channel tools share their admitted binding across both operations. The tool registry supplies the executing identity, and the adapter checks the caller in the transaction used for retrieval. The existing worker restriction pins the chat before queuing. Search intersects the Thread filter with the session and owner filters. An explicit target skips project ranking but still requires caller authorization. The queued paired operation compares the original path and rechecks the grant, including cancellation. Mounted execution and contract results are separate.

## Mounted caller scopes

The [serial gateway library run](../../../.jait/artifacts/bible-acp-edit-01a2bd25/mounted-regressions-serial.log) passed all 51 selected tests. Execution `f85204c7-5eb4-494b-bae4-79c72b87269a` confirmed Cargo exit zero and matched all 15 selected inputs before, after, and against the working tree.

Native history accepted the current owner and rejected a changed origin even with an explicit target. The restricted worker stayed within its attached chat, and a paired caller could no longer read with a revoked grant. This covers the registry and copied-grant fixtures. Workspace binding and conversation contracts have separate checks.

## Paired path and conversation contracts

The [conversation tool contract](../../../.jait/artifacts/contract-parallel/run-ybfHhu/4-gateway_rust_conversation_tools.log) passed all 12 cases, including exact trace scoping, real indexed search and context ownership over supplied identity. Inspection `72a6fdfc-a28e-4d61-97bd-b43ea24c9a72` tied the passing mounted paired fixture to the same-root sibling move. The old binding refused both reads, a fresh binding allowed both, and grant withdrawal and cancellation revoked access. The paired fixture uses a private database and registered test grant.
