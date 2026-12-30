## Decisions

Keep the common project instructions stable across requests. Coding stays a first-class capability even for a short request such as “fix it”. Keep the provider's coding conventions and the user's project instructions. Treat an investigation or explanation as a question until the user asks for an edit. Add detailed presentation guidance only within the current capability scope. Reuse an existing external session without tying its identity to the wording of a request.

Use the current turn's authorized tool definitions as the sole source of schemas. Keep a direct path to create and inspect goals and make the other controls available on first use or for existing goals. Limit the reminder to one request after four completed rounds and leave it out of saved messages.

Carry the manual-only flag from skill metadata through routing and check it again before loading. Do not send unrequested manual skills to a scorer. Treat personal reflection as a local lookup task, with explicit checks of dates, sources, later corrections and uncertainty. Keep it separate from memory profiling and other programming work. Preserve existing source checks and use no background dump of the user's history. An unsupported spoken lookup must never be treated as an empty search.

## Verification and rollout

Compare representative offline Rust requests with identical permissions, coding task and model. Keep estimates separate from charges. Test native and external instructions, changed scope, discovery, manual and automatic routing, English and German recall, voice and multi-round turns. Release separately through the normal gateway process. Reverting the code changes restores the previous behavior without converting stored records.
