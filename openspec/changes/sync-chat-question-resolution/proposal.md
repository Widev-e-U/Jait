# Update chat as soon as a question is resolved

## Why

Answering a Q&A prompt dismisses the form, but the transcript still says it is waiting until another tool result arrives. The chat list can also show the old question while it waits for a separate update.

## What changes

Use the existing question resolution event to update both displays for that request. Show a locally submitted answer only after the gateway accepts it. Preserve the gateway's current access checks, event payloads, and tool history.
