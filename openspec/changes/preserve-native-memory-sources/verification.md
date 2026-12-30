# Native memory source verification

Inspections `72a32d94-6dee-4384-8f86-81961ba40fca`, `0e448a1d-46c7-4787-97e0-e5d9da59a0c2` and `df0b15cb-983b-4266-ab87-3104a05a148d` compared the [duplicate and audience requirements](../define-rust-gateway-product/specs/context-management/spec.md#scenario-duplicate-entries-have-compatible-permissions) with the native adapter. A same-source save corrects the entry. Otherwise the engine may reuse an ID on exact or similar wording. In the native store, matching owner and project do not imply matching sharing settings or retention. The single stored source then changes. Search ranks every visible row independently.

## Validation and original behavior

Execution `c73c9503-036c-4d89-91ab-b6911557f10d` on `term-01a2c18d-a239-7960-9067-b156aeaa76e1` passed [strict validation](../../../.jait/artifacts/bible-sources-01a2bd25/strict.log) before implementation. Baseline execution `5304a705-5e7d-4ba5-a6bf-0a1013417eb4` on `term-01a2c18e-24be-7427-ad87-9d178cd80944` verified the [original inputs](../../../.jait/artifacts/bible-sources-01a2bd25/before.sha256) and [reproduced lost sources](../../../.jait/artifacts/bible-sources-01a2bd25/baseline.log). The [standalone fixture](../../../.jait/artifacts/bible-sources-01a2bd25/baseline.rs) saved an exact project match from a different private chat and repeated a contact preference in a personal chat. The existing IDs changed source in both cases. Neither original reference survived a separate database query. The six other storage tests still passed.

## Source and ranking comparison

The initial storage checks in `47979a90-f947-47f7-b6c7-b7d02fe75ab4` passed on the first draft. Execution `94a327a1-5ead-45ae-a8bc-0508b7eff4d3` then found that only three new regressions failed on the original implementation. The [first comparison](../../../.jait/artifacts/bible-sources-01a2bd25/first-comparison.log) showed why checking two selected results could miss a third duplicate. The revised test checks the full matching set as well as the two-result limit.

Execution `d358fa67-ddbc-46f1-8eb0-247ced237005` on `term-01a2c191-1dd7-701a-9e80-8629362e5a21` compiled the [comparison](../../../.jait/artifacts/bible-sources-01a2bd25/compare.py) with the current memory engine, scorer, entries, SQLite backend and native storage operations. It used cached dependencies for migrations and session lookup. All four new cases [failed on the original](../../../.jait/artifacts/bible-sources-01a2bd25/original.log), with six passing controls. [All ten passed](../../../.jait/artifacts/bible-sources-01a2bd25/corrected.log) on the [proposed patch](../../../.jait/artifacts/bible-sources-01a2bd25/sources.patch). The database checks include separate owner and member views, unchanged shared provenance and expiry, a near match in a shared chat, exact contact duplicates, tie handling, limit competition, differing retention and case, foreign exclusion and the surviving source after a single deletion.

Inspections `55e70c7d-80fc-4242-a669-5a298bfcf278`, `b6e89740-026f-4377-9fd0-32747fea909a` and `6891aad4-ed8a-42be-a687-063b7352c1b4` followed the candidate query and scoring. Filtering runs before decoding candidates. The [scorer](../../../packages/gateway-rust/src/memory/scoring.rs) calculates document frequencies over the supplied set, so grouping must precede ranking. The proposed search selects one current contact record per identical content and expiration. No source list is appended to the response. The separate [management list](../../../packages/gateway-rust/src/routes/reminders/memory.rs) can still show each owned record. The patch excludes project entries from grouping and leaves cleanup and authorization predicates unchanged. Reassignment of legacy chat sources remains a separate data model concern.

Execution `87627eba-88c3-4c6d-ad4b-3f69040bdd10` confirmed patch applicability and the digest `85c40ead0d8e1cda2e5ae0d42ee4c031798af0160a60d6171ef44ba59627e2f8`. The current gateway batch guards both live inputs, so these comparison results precede application and mounted execution.

## Applied source and worker checks

Execution `ac427038-d13b-4028-90b1-f7cf0545beb8` on `term-01a2c066-39e4-75fd-b5e5-7423527fb7e2` applied the reviewed two-file patch after checking its digest. Formatting and whitespace checks passed. The [live changes](../../../.jait/artifacts/bible-sources-01a2bd25/after.sha256) matched the comparison inputs. The [gateway check](../../../.jait/artifacts/bible-sources-01a2bd25/gateway.py) verified 32 focused and 78 wider paths, retaining the unrelated [module addition](../confirm-native-entry-removal/verification.md#gateway-admission).

Execution `ffe22ce1-e319-4896-8830-47bb8cc5bd85` on `term-01a2c19a-5c8f-7566-8d1b-b73b1b3d5cc0` passed [12 local checks](../../../.jait/artifacts/bible-sources-01a2bd25/worker.log). The [probe](../../../.jait/artifacts/bible-sources-01a2bd25/worker.py) used the applied storage, ranking, local binding and database dispatch code with cached gateway dependencies, including the tool factories, worker and migrations. It excluded paired dispatch and the consent registry. The [tool fixture](../../../.jait/artifacts/bible-sources-01a2bd25/local-worker.rs) checked the saved source despite a forged field, one visible preference, denial of foreign deletion, recovery of the original after forgetting the newer copy and refusal of all three operations after a path change. Direct reads matched the initial rows after cleanup and denials.

Inspections `d2a8145d-49c9-4183-83c2-2f884bc44f70`, `936ad1e3-68c8-4bc2-8997-7082a9fa4c53` and `5b38b205-a3a5-48b4-9b49-6a6b662484cb` traced the registry's use of the executing identity and the three factory arguments. Search keeps the existing memories and reminders response. The full registry, authority and contract checks remain separate.

## Frozen compiler check

Execution `603f9816-6e3b-4039-86fd-a114781eba8e` on `term-01a2c066-39e4-75fd-b5e5-7423527fb7e2` finished [compiling test targets](../../../.jait/artifacts/bible-sources-01a2bd25/compile1-compile.log) with warnings after 500 seconds in the build queue. The [live comparison](../../../.jait/artifacts/bible-sources-01a2bd25/compile1.log) then failed because the provider catalog in `channels_mount.rs` changed. No tests ran. Inspection `01ac45f6-6509-4243-98db-7d3f05ff5ac6` confirmed both outcomes. The next snapshot retains the [provider control changes](../../../.jait/artifacts/bible-member-01a2bd25/channels.diff) and the concurrent [Plan Run fixture](../../../.jait/artifacts/bible-member-01a2bd25/plans.sha256). The library selection now includes the project chat catalog test.

## Mounted source and ranking controls

The [serial gateway library run](../../../.jait/artifacts/bible-acp-edit-01a2bd25/mounted-regressions-serial.log) passed all 51 selected tests. Execution `f85204c7-5eb4-494b-bae4-79c72b87269a` confirmed Cargo exit zero and matched all 15 selected inputs before, after, and against the working tree.

The mounted scoped memory fixtures preserved separate storage sources and audiences, avoided reuse of a private entry for a shared save and grouped only equivalent preferences in search. The executing-session registry and foreign-ID denials passed in the same run. The Rust memory contracts have separate evidence.

## Memory contracts

The [Rust memory suite](../../../.jait/artifacts/bible-acp-edit-01a2bd25/owner-profile-history-contracts.log) passed all ten cases, and the [memory tool suite](../../../.jait/artifacts/contract-parallel/run-ybfHhu/0-gateway_rust_memory_tools.log) passed all 11. The mounted cases covered the distinct-source and exact grouping scenarios directly. Other suites in the storage batch had separate failures.
