# Chat question resolution verification

The [Chromium regression](../../../tests/e2e/tool-results.spec.ts) uses the real prompt, session row, message renderer and gateway WebSocket handler with controlled HTTP and socket responses. It withholds the next tool result and the separate session wait update.

Before the change the submitted event closed the form but left one question wait icon where zero were expected. The transcript showed zero answered cards where one was expected. An accepted local answer also left the answer field missing. The same assertions passed after the change. Tests also cover a failed submission followed by a successful retry, both delivery orders, a later tool result, and cancellation while another question is still open.

A [late poll check](../../../apps/web/src/components/chat/user-question-calls.test.ts) exposed a further ordering case. A delayed pending result replaced the final answer with "Answer submitted". The same check now keeps the final answer or failure. The [state checks](../../../apps/web/src/hooks/useChatWaits.test.ts) include delayed snapshots, other sessions, secrets, duplicate events and login reset.

The browser handoff fixture mounted the prompt without the app's shared gateway listener. Three tests timed out waiting for the prompt. After mounting that listener and targeting only its authenticated fixture socket, the original three response paths passed.

Local evidence is under `.jait/artifacts/question-resolution/`. The recording uses sample data. The tests do not contact a production account or change the managed gateway.
