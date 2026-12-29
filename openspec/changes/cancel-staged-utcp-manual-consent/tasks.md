## 1. Stage cancellation

- [x] Wait for the individual consent decision with the caller's cancellation token.
- [x] Reuse the consent queue cancellation claim and finalization for the stage's pending request.
- [x] Verify deterministic cancellation before, during and after the decision. Include late approval rejection and an active-caller control.
- [x] Check that the fixture preserves saved manual bytes and the public writer stays disabled.
