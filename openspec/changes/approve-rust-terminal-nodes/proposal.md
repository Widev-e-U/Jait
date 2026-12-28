## Why

A new terminal node currently asks for gateway credentials in the terminal and leaves capability grants to a later settings visit. The Rust gateway should let the signed-in user approve the device and choose its abilities in one browser visit.

## What Changes

- Offer Node in interactive terminal setup and print an approval link on the selected Rust gateway. The signed-in approver can act directly from the link.
- Use the gateway's existing browser sign-in, including OIDC, before showing the approval form. Preserve terminal sign-in for older gateways that do not offer browser pairing.
- Display the identity of the requesting device and the access being granted. Let the approver select the node abilities before approval.
- Connect the approved node automatically, ask for local folder trust, and start normal terminal chat in a project registered to that node.

## Impact

- Rust gateway pairing, node permissions, project sessions, and terminal client.
- Shared browser sign-in and the new node approval view.
