## 1. Implementation

- [x] 1.1 Remove thread approval projection and controls.
- [x] 1.2 Carry the admitted thread scope into tool execution and prevent thread-owned approval waits.
- [x] 1.3 Keep paired provider sandboxes while preventing interactive thread permission waits.
- [ ] 1.4 Use inherited Thread authority for verified child starts and passive Team Chat updates.
- [ ] 1.5 Verify Thread execution, Chat approval, and scheduling regressions.

## 2. Remove Thread approval ownership

- [x] 2.1 Separate local and paired Thread protocol handling from Chat approvals.
- [x] 2.2 Resolve scoped project calls against the live assignment, including partial provider requests.
- [x] 2.3 Verify positive, restricted, cancelled and interactive paths with focused Rust tests.
- [x] 2.4 Deploy the tested Thread patch and verify actual self-check tool results. The active build includes other changes. Mistral used project tools successfully, though some requests still recorded a skip decision.
- [x] 2.5 Preserve the provider's update order for partial calls and repeat the regression check.
