## 1. Machine access
- [x] 1.1 Add owner-scoped inventory, project bindings, policies, credential storage, pause and removal.
- [x] 1.2 Implement checked SSH, gateway and paired transports with private fixed-purpose admin input.

## 2. Managed execution
- [x] 2.1 Implement bounded health checks, capacity selection, reservations, recovery and history.
- [x] 2.2 Implement supervised workspaces, optional virtual displays, observation, cancellation and retention.
- [x] 2.3 Connect authenticated routes, native and provider tools, policy and discovery.

## 3. Owner experience and verification
- [x] 3.1 Add shared types, client calls and Network controls.
- [x] 3.2 Document setup, credentials, safety boundaries, recovery and operation.
- [x] 3.2a Reuse tasks and limits in a fresh paused enrollment without copying credentials or permissions.
- [x] 3.2b Share automatic restart limits across projects using the same worker and service.
- [x] 3.2c Stop before launching a job step after cancellation or a disk limit.
- [x] 3.2d Reset sensitive permissions and password choices when an enrollment draft changes destination.
- [x] 3.2e Verify that discovered tools follow the same project access rules in direct and nested requests.
- [x] 3.2f Stagger health checks across projects on one worker and warn only the owner when intervention is needed.
- [x] 3.2g Keep credentials on the selected gateway and refuse password submissions over remote HTTP.
- [x] 3.3 Verify the scenarios with isolated Rust, worker and UI tests, rendered screenshots and strict specification validation.
