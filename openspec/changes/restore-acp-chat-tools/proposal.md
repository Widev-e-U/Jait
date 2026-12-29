## Why

Ordinary chats using an Agent Client Protocol (ACP) provider cannot find or call email tools. The provider adapter hides registered email tools and omits the services behind them. It also omits plan tools and lacks direct calls for threads, meeting notes and agent profiles that the chat executor already provides.

## What Changes

Use the existing live, local chat grant for discovery and execution in personal and project chats. Preserve session ownership, user settings, file scope and action review.

## Impact

Rust gateway provider tool discovery, dispatch and regression tests. No mailbox configuration or stored permissions change.
