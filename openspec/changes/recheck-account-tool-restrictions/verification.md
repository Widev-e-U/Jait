# Account tool restriction verification

## Source baseline

The [settings reader](../../../packages/gateway-rust/src/services/users.rs) reads the owner’s persisted tool policy. The [project tool builder](../../../packages/gateway-rust/src/runtime/chat_tools.rs) passes the turn's tool list to the [consent executor](../../../packages/gateway-rust/src/security/consent_executor.rs). The executor checks the snapshot at admission and validates live execution authority before delegating the effect. The saved account policy needs a fresh read at these boundaries.

## Before implementation

Execution `309099de-30fd-4fab-9c34-e859e474ad74` on terminal `term-01a2c7c6-323b-7eb5-a5a7-ba94057530ff` passed strict validation of this change before any executor edits. [OpenSpec log](../../../.jait/artifacts/bible-acp-edit-01a2bd25/account-tool-restrictions/spec-before-executor-6C4eKR.log)

Execution `ff4d96cb-0a84-4b37-8fac-0a69a6abc174` on terminal `term-01a2c7dc-e48c-7a3b-88f1-f836582de7dd` passed strict validation of the policy-decoding and preference-update scenarios before those runtime changes. The settings audit found that the shared string-list reader discards malformed tool settings and that an unrelated settings write can replace them with the decoded default. The older settings migration allows an unset tool policy. [Strict validation](../../../.jait/artifacts/bible-acp-edit-01a2bd25/account-tool-restrictions/spec-before-policy-decode-pnTR74.log)

## Implementation inspection

The [shared executor](../../../packages/gateway-rust/src/security/consent_executor.rs) uses its bound owner ID and the existing [account settings reader](../../../packages/gateway-rust/src/services/users.rs). The authenticated [Chat factory](../../../packages/gateway-rust/src/runtime/chat_settings.rs) and [tool mount](../../../packages/gateway-rust/src/runtime/tools_mount.rs) pass that database into the [project tool builder](../../../packages/gateway-rust/src/runtime/chat_tools.rs). The tool mount supplies the same binding to scheduled actions and to [paired provider calls](../../../packages/gateway-rust/src/runtime/channels_mount.rs). The [Plan Run tools](../../../packages/gateway-rust/src/services/plan_worker/agent.rs), [Plan Run command gate](../../../packages/gateway-rust/src/services/plan_worker.rs), [goal check commands](../../../packages/gateway-rust/src/runtime/chat_loop_gate.rs) and [voice delegation host](../../../packages/gateway-rust/src/runtime/voice_assistant_ws/delegation_host.rs) use the existing project executor with their account database.

The executor checks current settings before tool preparation and again before calling the delegate. The final read follows any consent wait and the existing effect authority check. The check includes the components of the combined reader and the browser navigation and evaluation dependencies. A file batch applies current settings at each step. The [paired device dispatch check](../../../packages/gateway-rust/src/runtime/tools_mount.rs) also checks current owner and settings when a queued device action is sent.

Execution `5b0988e3-f5b4-4308-b293-13bfb2ebc0ab` on terminal `term-01a2c7d1-a643-7cdd-80fa-e3f226710531` passed strict validation of this change and the product specification, the gateway preflight, and whitespace checks.

## Runtime verification attempts

Execution `a4328300-9e6d-46eb-9e75-72d0b09da5f1` on terminal `term-01a2c7cf-9845-7a87-9df0-d9eb122b2161` stopped at compilation because the new test fixture referenced an undeclared crate. The retry uses a disposable project directory with the same create-and-cleanup pattern as adjacent gateway fixtures. [Compilation output](../../../.jait/artifacts/bible-acp-edit-01a2bd25/account-tool-restrictions/dispatch-cases-7dqsTv.log)

## Remaining source access checks

[Decisions 8 to 10](../define-rust-gateway-product/decisions.md#8-enforce-persistent-administrator-restrictions-across-providers-and-models) require a persistent restriction on named sources, a separate way to suppress previously saved information, and an explicitly authorized exception for a particular task. The source restriction needs these runtime checks.

- **Native file tools.** The [project tool host](../../../packages/gateway-rust/src/runtime/chat_tools.rs) resolves project paths before using the [scoped file helper](../../../packages/gateway-rust/src/security/scoped_file.rs) for file and directory operations. The [filesystem surface](../../../packages/gateway-rust/src/surfaces/filesystem.rs) and [tool permissions](../../../packages/gateway-rust/src/security/tool_permissions.rs) have their own configured path checks. A saved source rule needs to reach each boundary, including the combined reader and file operations that return existing content.
- **Search.** The [Chat search mount](../../../packages/gateway-rust/src/runtime/project_search_tool.rs) narrows the root or exact file based on the request. The [search filesystem](../../../packages/gateway-rust/src/services/project_search/filesystem.rs) can check paths before opening them. Apply the saved rule before enumeration and reads and carry it into reuse of indexed candidates. Test denial for the named file alone and within a wider permitted search.
- **Automatic context.** The [Chat prompt builder](../../../packages/gateway-rust/src/runtime/chat_instructions.rs) loads owner-only global instructions from a [resolved file](../../../packages/gateway-rust/crates/prompts/src/lib.rs) and derives project instructions from [authorized project records](../../../packages/gateway-rust/src/services/projects.rs). A file exclusion needs to apply before automatic file reads. Exclusion of project records or derived facts needs its own source identity and rule.
- **Shell and provider work.** The [terminal runtime](../../../packages/gateway-rust/src/runtime/chat_terminal.rs) passes a command to a claimed terminal. The [ACP runtime](../../../packages/gateway-rust/src/runtime/chat_acp.rs) receives permission callbacks for provider-owned actions that request permission. Enforce the saved rule where the execution environment can constrain it. Otherwise refuse the affected operation before command or provider dispatch. Recheck queued work, provider changes and delegation under the same owner's saved rule.
