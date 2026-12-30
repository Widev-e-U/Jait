## 1. Policy

- [x] 1.1 Record the owner's rule in the Jait Bible and product authorization spec.
- [x] 1.2 Apply the active chat mode to provider requests without changing caller authority.
- [x] 1.3 Steer native and provider agents to evaluate each request and ask in chat before uncertain calls. Keep the request unsent unless the user agrees.

## 2. Verification

- [x] 2.1 Test Full Access execution, Supervised approval and independent restrictions.
- [x] 2.2 Verify request binding, safety checks, formatting and strict OpenSpec validation.
- [x] 2.3 Check the assembled instructions for routine requests, uncertainty, refusal and no reply.
- [x] 2.4 Verify that switching providers preserves thread scope and cannot authorize an external request.

## Gateway verification

Execution `b902bc1e-3751-47ff-99fa-7e55751a1fb5` passed all three mounted Rust cases with unchanged scenario inputs. The tests used local effects and simulated requests. [Gateway run log](../../../.jait/artifacts/bible-acp-edit-01a2bd25/decision-36/external-request-scenarios-OrRL2M.log)

- `external_requests_follow_the_live_chat_mode` allowed routine Full Access search, fetch and enabled MCP calls without creating a saved approval. It denied a forbidden destination, rejected a Supervised request on the owner's decision, required review for a supervised handoff and denied an out-of-scope Thread call without queuing an approval. [Consent executor test](../../../packages/gateway-rust/src/security/consent_executor.rs#L1848)
- `external_requests_are_assessed_before_provider_and_scoped_tool_calls` checked the assembled native and provider instructions. The instructions require an answer in chat before an uncertain request and leave the request unsent after refusal or no answer. [Instructions test](../../../packages/gateway-rust/src/runtime/chat_instructions.rs#L471)
- `send_with_new_provider_continues_the_same_persona_thread` verified that a replacement provider starts a new session on the same saved Thread and preserves its agent. The provider selection update in Rust changes only the provider, model, reasoning effort and provider session fields. The Thread's saved scope and mode still govern its calls. [Thread tool and tests](../../../packages/gateway-rust/src/tools/thread_tools.rs#L2483)

Source inspection confirmed that the consent executor checks enabled tools and current caller authority before executing the bound web effect. Email delivery still requires its separate chat confirmation. [Consent executor](../../../packages/gateway-rust/src/security/consent_executor.rs#L1127)
