# Project skill revision verification

## Specification and legacy storage

The proposal, design, two requirements with six scenarios and tasks passed strict OpenSpec validation with the parent decision record at 14:20 UTC in execution `8b6ec08a-90da-4ebb-ae5f-b24535a04d7a`. Jait recorded the first applied Rust patch at 14:23 UTC in execution `0c63738e-5982-44a7-b8fa-0a9eb6c1a4c7`. The updated design passed again before running the gateway scenarios.

Execution `f47fabae-eeb3-4042-81c1-d0b58da3b542` applied the actual migration to a legacy fixture containing pending, applying, applied, rejected and reversal rows. Pending and applying forward revisions need a test before a new publication. Previously resolved rows and reversals retain their review history. Test evidence starts empty. SQLite rejects an incomplete passing row and removes evidence when its proposal is deleted. [Migration verification](../../../.jait/artifacts/bible-acp-edit-01a2bd25/decision-36/legacy-skill-migration-rGlo3J.log)

## Source inspection

The Chat and scheduled proposal entry points set the test requirement in Rust. The project owner can start a test only for a pending proposal in an active, local project with an eligible same-project source. The validation service reads the bounded case file by regular-file descriptor inside the pinned skill directory. It checks project authority, the active base, the current case file, the candidate and the configured model again around the model calls and before saving a result. [Chat tool](../../../packages/gateway-rust/src/tools/project_skill_proposals.rs) · [Scheduled reviewer](../../../packages/gateway-rust/src/runtime/skill_review.rs) · [Test service](../../../packages/gateway-rust/src/services/project_skill_proposals/validation.rs)

The test request carries the exact staged Markdown and one synthetic prompt. The route builds no tool list. The completion helper rejects a refusal, incomplete reply or tool call before a comparison can pass. The gateway compares the reply to the expected output locally. The report retains case names, outcomes and the revisions they cover. [Test route](../../../packages/gateway-rust/src/routes/skill_proposals/test_run.rs) · [Configured model transport](../../../packages/gateway-rust/src/services/jait_llm.rs)

The gateway checks a current passing result before committing an owner approval and again before publishing the replacement. Both checks use digests of the candidate and the cases next to the active file. An interrupted apply can record an already published exact revision. If it would replace bytes on disk, it goes through the current evidence and base checks. The saved prior contents, explicit rejection and reviewed restoration continue through the existing proposal path. [Publication service](../../../packages/gateway-rust/src/services/project_skill_proposals.rs)

## Mounted Rust scenarios

Execution `de9d3028-bea9-4561-aaea-7d082ec0573d` passed seven focused cases with unchanged scenario inputs. The owner-only route ran the staged Chat candidate against both fixture prompts. A wrong answer, an incomplete model reply, a fixture symlink, another account, another project, and a submitted pass flag all failed to create passing evidence. A changed fixture invalidated the in-progress run. A superseded response could not replace a later passing result. Applying with changed cases or base bytes, and resuming an old approval without evidence, preserved the active file. A subsequent owner approval of the tested revision published its exact bytes and returned the stored report on repeated approval and detail reads.

The existing mounted cases passed for explicit owner proposals, exact restoration, isolated source denial, tool rebinding denial and rechecking the evidence that prompted a scheduled review. The scheduled reviewer’s new proposal required its own passing run. [Mounted scenario log](../../../.jait/artifacts/bible-acp-edit-01a2bd25/decision-36/mounted-skill-validation-fnZZxN.log)

## Authenticated Rust scenarios

Execution `44b6dfb8-f2ca-4484-be8f-37e195b687f6` passed the owner project skill proposal review through the gateway binary. The authenticated regression cases for the private responsibility runner and Team Chat delivery also passed. The runner verified unchanged inputs and review records. Execution `334bcadc-0b34-44e5-82c4-031e1fb539db` matched all 1,173 frozen Rust source and test inputs and the review records to the current checkout. [Verified binary report](../../../.jait/artifacts/gateway-rust/matrix-batch-xiy9vc5u/report.json)

## Shared gateway checks

Execution `64813ef7-afc5-423c-a3b3-83848cc37c64` passed native preflight and whitespace checks. The generated API inventory comparison in execution `0082265e-b2ca-4933-afe7-827bb051081e` attributed its only difference to the download client reference. The shared matrix also flagged a generated counter and review fingerprints for the model service and assistant profiles. That run preceded the refresh of the shared review records. [Static checks](../../../.jait/artifacts/bible-acp-edit-01a2bd25/decision-36/gateway-static-NIFpZH.log) · [Inventory comparison](../../../.jait/artifacts/bible-acp-edit-01a2bd25/decision-36/api-inventory-drift-3hfWCV.log)

Execution `6506994f-cac1-42bc-881c-f734a03f538f` passed the authenticated owner proposal review, private responsibility runner and Team Chat delivery cases. Its final review check exited 1 after the shared review ledger changed during the run. Execution `1e82915f-2714-4920-a027-03814f19d17e` compared the saved logs and input manifest with the live checkout. The updated review rows matched the review inputs from the run. A separate Rust tool file differed from the frozen source, so a refreshed binary run followed. [Initial binary report](../../../.jait/artifacts/gateway-rust/matrix-batch-xt5pw5au/report.json)

Execution `c71d645e-4ea3-4c21-90ee-a018244f18a3` passed native coverage preflight, API inventory, live review fingerprints, generated matrix and whitespace checks. [Current gateway gate log](../../../.jait/artifacts/bible-acp-edit-01a2bd25/decision-36/current-gates-LsTRXu.log)
