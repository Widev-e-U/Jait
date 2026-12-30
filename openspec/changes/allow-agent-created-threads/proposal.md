## Why

Saved agents can continue a thread or hand work to a teammate, but the gateway rejects their own requests to open a new thread. Agents need to be able to start separate threads for authorized work.

## What Changes

- Allow saved agents to create and start delivery and delegation threads through `thread.control` in both gateways.
- Apply the existing access, project scope, and lifecycle checks to agent-created threads.
- Verify that scheduled project checks retain their recorded consent and tool scope when opening work.
