# Question reconnect snapshot verification

Strict OpenSpec validation passed before the runtime edit in execution `87dde08e-6d1e-4a58-8201-d0c070435d1d` on terminal `term-01a2be47-783b-778b-9851-9d46923db845`.

Before the fix, the subscription read pending questions before asynchronous ownership checks and queued its snapshot afterward. The live resolution callback can enqueue during that wait, and the web reducer replaces its list from the next snapshot. The subscription now queues the current owner-scoped identities under the same hub lock as live question events. The question registry releases its pending lock before notifying observers. The subscription checks each encountered session outside the hub lock, rechecks the exact socket when it queues, and uses the existing delivery-time ownership check. Preparation has a two-second deadline. The client keys questions by request ID and replaces its list from the snapshot.

Formatting and whitespace checks passed in execution `de8f54bf-9001-4e97-8696-601626b056eb` on terminal `term-01a2be4f-0606-7e36-a3a2-833c982939e7`. Execution `88254321-86c0-48a7-a877-c1c0adacb14e` on the same terminal passed all 13 checks. The reconnect tests cover a question settled during an ownership lookup, newly raised requests in both known and previously unseen sessions, a denied session, reauthentication and a replaced socket with the same client ID. The batch also passed the existing live delivery and resumable answer tests and both direct question tool checks.

All three browser pending-question reducer tests passed. They cover deduplication by question ID and replacement from the reconnect snapshot. These checks ran in execution `38d3c2bc-61f0-4a38-95d7-075af0ff8add` on terminal `term-01a2be54-450f-74a0-a7b0-6433fc839430`.
