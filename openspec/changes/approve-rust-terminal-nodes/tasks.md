## 1. Browser approval

- [x] Add bounded approval requests and terminal-only credential delivery.
- [x] Add the browser approval screen with OIDC sign-in and ability selection.

## 2. Terminal onboarding

- [x] Connect interactive node setup to browser approval and persist scoped device credentials.
- [x] Connect the node, record the trusted folder as a project, and open terminal chat with provider and model selection.

## 3. Verification

- [x] Cover credential boundaries, approval and denial, and trusted folder registration.
- [x] Validate OpenSpec and verify first-run setup against the Rust gateway and browser fixtures.

## 4. Link-only approval

- [x] Remove confirmation codes from the terminal request and the browser approval form.
- [x] Verify signed-in approval, OIDC return and terminal-only credential redemption.
- [x] Verify older gateway compatibility when the browser pairing probe is rejected before routing.
- [x] Verify the gateway build and trusted-folder scope for terminal node project search.
