# Local team Thread steering verification

The OpenSpec passed strict validation before runtime edits in terminal executions `fd93e988-1bd4-478b-9bb9-47c5438a1c3b` and `b4bb044a-f39e-45dc-bf05-eb46facc997d`.

The local steer resolves the owner and existing workspace access before reserving the active delivery. Reservation and the prior result write share the authorized database writer. The prior turn can drain while its delivery remains running. The replacement rechecks that delivery, the session, the current assignment and handoff, the project and cancellation before the writer publishes the applied notice. The old finish cannot publish a room result after the handoff is reserved. The replacement uses the ordinary settlement path for the same delivery ID. Cleanup can release only that still-running delivery, and cannot overwrite a stop. The paired steering queue still uses its existing path.

The notice uses the authorized room's existing discussion message format and only names the fact that work was redirected. It has no recipients, attachments or private Thread references. The correction stays in the Thread.

The first gateway run filtered by `team` passed 79 tests and failed the foreign-owner check in execution `fab10492-4053-499c-b7b3-7b93f02d8a9d` on terminal `term-01a2bd62-115c-736d-9060-da407f5fda42`. The fixture added a foreign bearer token to a request that already carried the owner token. The corrected fixture builds the request with only the foreign token and still expects a 404 and an untouched delivery.

The corrected gateway run passed all 80 team-filtered tests in execution `aac357f2-74be-4fad-a7f8-09061926b294` on terminal `term-01a2bd70-aa22-70e6-b737-276c666c9062`. The HTTP fixture confirmed the foreign-owner denial, unchanged independent delivery, ordinary settlement of the replacement, a stop during preparation, an altered handoff binding and provider preparation failure. It checked the assignment and notices in stored room history and checked that correction text stayed out of the notice.

The isolated gateway binary passed `thread_steer_replaces_a_turn_waiting_for_consent_through_the_binary` in execution `fa3a5d53-90cc-4ce1-8081-d7d0976a87fb` on terminal `term-01a2bd77-2e1b-7ffc-9c0b-a7cb67ec3972`. It exercised a standalone Thread without a team delivery and verified that the replacement turn completed and the superseded consent was cleared.
