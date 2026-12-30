## Why

Chats and Threads share the session store. The Rust gateway treats some Thread tool calls as supervised Chat calls, which can either queue an approval the worker cannot answer or deny an action it already has authority to take.

## What Changes

Use the admitted Thread execution scope for ordinary tools, including passive Team Chat updates and starting or resuming a child Thread with verified inherited authority. Keep interactive approval with Chats, decline ungranted Thread actions without waiting, and exclude legacy approval controls from Thread activity.

## Impact

Thread activity, provider permission handling and gateway tool consent.

## Provider callbacks

A self-check can finish with every project call skipped when the provider sends a permission request with a display title or just a call ID. Route provider requests for Threads directly through the admitted execution scope. Keep the Chat approval service exclusive to Chats.
