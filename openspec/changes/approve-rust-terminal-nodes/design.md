## Decisions

The terminal creates a short-lived request against its chosen gateway. The browser link contains a request identifier. A separate polling secret stays on the terminal, and the approval screen verifies a code shown there. The terminal builds the approval URL from the chosen origin. The browser uses its normal authenticated gateway session and returns to the request after OIDC sign-in.

The approval screen describes the access the terminal receives and allows individual node abilities to be enabled. Abilities start disabled. Only an authenticated user authorized to grant them can approve the request. The terminal receives device credentials through the polling channel after approval. Its chat credential is restricted to that device's chat purposes. Credentials stay in private local state, are scoped to the selected gateway and device, and may be revoked from the gateway.

The approved node registers over the existing WebSocket connection. After the user trusts a canonical local folder, the terminal creates a chat session using the node ID and folder. The Rust session service records or reuses the project for that node. Chat uses the existing provider catalog and streaming API. The headless node command remains available for unattended use.
