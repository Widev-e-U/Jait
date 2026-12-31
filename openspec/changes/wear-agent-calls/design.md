## Context
The watch owns speech input and playback. The paired phone holds gateway credentials. Jait accepts a saved persona per chat turn and resolves that person's provider, model and restrictions on the server. Team room deliveries can launch work and depend on thread execution settings.
## Decisions
- Carry a compact roster of callable profiles including stable IDs, roles and reporting relationships. Include profiles without chat history. Exclude paused people from new calls.
- Open the saved direct conversation for one agent. Start a fresh shared call session for several, without importing private chat transcripts. Only send a spoken request after the wearer starts a call. Require an explicit saved persona for each agent turn.
- Route explicit names before topic and hierarchy. Give the most senior attendee the default turn, account for relevant roles and follow-ups, and order all requested replies. Wait for a matching, complete response and the end of playback before the next speaker or microphone.
- Assign distinct voice presets where possible, keyed by agent ID on the watch. Use installed speech voices and pitch/speed differences when few voices are available. Let the wearer preview and change a preset. Leave the regular Jait voice alone.
- Reuse the web globe geometry and state colors in a native watch view. Respect reduced motion. Show the current speaker and a reachable hangup button.
- Keep coordinated mentions together when deciding who was asked to speak. A request to hear from two agents invites both, while a question about them leaves the floor with the addressee.
- If the built-in recognition service cannot connect, release it and use the system voice prompt for the rest of that call. Permission denial and hangup always stop input.
## Risks
Speech engines, installed voices and recognition services vary. Bound timeouts, correlate responses to the active request and release speech services on exit. A late phone response must never reopen the microphone or launch another turn.
