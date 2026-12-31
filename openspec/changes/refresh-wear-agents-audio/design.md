## Context
The phone owns gateway credentials. Wear OS renders native Android views.
## Goals / Non-Goals
Keep the web list's identity and activity cues in a round viewport. Keep typed replies.
## Decisions
Use a compact optional snapshot list for agents with chat sessions. Recent chats alone omit inactive profiles. Reuse the paired phone chat transport and Android speech services so secrets stay on the phone. Start the microphone service only while resumed and allow platform encoder defaults if explicit settings fail.
## Risks / Trade-offs
Speech services and codec support vary. Stop listening when leaving a call, prevent microphone contention and preserve recordings awaiting upload.
