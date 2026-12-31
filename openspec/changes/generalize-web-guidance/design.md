## Shared Web workspace

Use the existing page registry and real page components. The conversation remains mounted in its original tree and owns its composer. Reuse the thread list independently of the thread composer. Keep the underlying chat route and session intact. Give the user a page picker, movement, pin, minimize, return and stop controls. Starting a manual session grants no agent access. Route ordinary page links, Settings tab links and navigation shortcuts through the same page picker while it is active. Keep links to specific chats or records on their existing route. Keep the workspace tools menu keyboard accessible and its footer stable across sidebar widths.

## Control contract

A React control registers a stable page-local name and static explanation. Only explicitly wired view changes can be activated. The client resolves a unique, visible registration in the active surface, confirms visibility after positioning and returns only safe state. Neither markup in a message nor arbitrary form content grants an action. Auth, approval and execution remain outside this contract.

Register the visible field boundary when a search bar groups an icon, a text input and a clear button. Keep the text input’s focus reference separate. Draw the search outline inside the field so a flush toolbar cannot clip it or shift adjacent controls. Give the user a thinner focus outline on the same boundary, including when the guide is off.

## Continuity and takeover

Use the same transition for every page. Respect motion preferences and provide a fallback. Move only when needed, minimize on small displays and keep the target clear of the panel. Pause on takeover or blocked controls and cancel stale work. Keep edited pages available if the agent disconnects. Do not initialize a guided view by saving a selection, migrating drafts or marking a conversation read.
