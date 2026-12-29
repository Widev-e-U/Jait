## Context

The native Model fits the request before emitting its context usage event. The context estimator groups input by system instructions, history, tool results and schemas. The native turn coordinator separately collects provider-reported input and output tokens. The existing terminal write stores those totals in the assistant message's context flow.

## Decisions

1. Attach the estimate basis where the native model emits the context usage event after projection. This covers the actual estimated contribution of each existing category in that request, including requests resized for a smaller window.
2. Keep provider totals and input estimates in their existing fields. Mark monetary cost unknown on the native stored summary when there is no provider billing information on that path. An absent provider usage report continues to produce no measured summary.
3. Reuse the existing owner and session checks for persisted context flow. Add only usage labels to existing outputs. The owner can inspect the summary through the trace with context flow enabled.

## Verification

Exercise the native model over a local provider fixture that reports input and output totals only. Inspect the emitted context estimates and the saved trace. Verify that a missing token report does not turn the estimate into measured usage and that a foreign owner cannot read the summary.
