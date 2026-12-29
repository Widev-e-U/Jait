# Queued mobile attention verification

Strict OpenSpec validation passed before implementation in execution `c90bf69d-3efc-433f-a7bf-c55e9034f785` on terminal `term-01a2bdb6-2e52-7da8-ad65-b6440be4ed11`.

Source tracing found that the session-wait registry raises questions and approvals through the shared attention service. It records an external notification receipt before spawning the mobile raise. Resolution clears the receipt before spawning the mobile clear. The mobile transport currently lists the owner's registrations and may wait for credentials without checking that receipt again, so a queued raise can start after the clear.

The mounted mobile attention sink now passes a queued receipt to the sender. After listing the owner's devices and acquiring push credentials, the sender reads the current receipt and confirms that the selected token is still registered to that owner. It then checks expiry using the current clock and computes the remaining push lifetime. Request serialization and transport admission follow without another asynchronous preparation step. The receipt lookup fails closed if the record is unavailable. The receipt is owned by the same notification ledger that resolution and dismissal update.

The change applies to queued raises. Clear events, ordinary chat notifications, alarms and the explicit device test use their existing dispatch paths. The original notification link and key accompany an eligible raise. A send already admitted by the push provider remains outside this check's control.

Strict validation passed again in execution `b08e3704-ceaf-4cb0-9b40-514d7b818dbd` on terminal `term-01a2bdad-5a37-7eab-924f-bfc99a2978b9`. The focused mobile, receipt and email batch passed in execution `e92ab9df-b12b-4c98-bcfb-d256eff6941b` on the same terminal.

All 82 focused checks passed. The mounted session-wait test delivered a live question only to the owner's phone and watch, with the original question link. It held a second raise at credential acquisition, settled the question, then observed no FCM send for the raise and two clear sends. The consent alert test suppressed a missing receipt, a receipt tracked only for a different owner, an expired item with a live receipt and a dismissed receipt. The explicit test push still reached the intended owner's device. The delivery checks used captured transport calls and no live push credentials. [Batch log](../../../.jait/artifacts/gateway-rust/bible-imap-attention-uojPqz.log)
