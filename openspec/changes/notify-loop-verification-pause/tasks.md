## 1. Specify

- [x] 1.1 Trace verification-pause attention against the reference turn handler and existing notification sink.
- [x] 1.2 Pass strict OpenSpec validation.

## 2. Implement

- [x] 2.1 Derive verification-pause attention from the current owning turn and persisted pause marker, including a goal created during that turn.
- [x] 2.2 Verify the saved goal and owner before recording the alert.

## 3. Verify

- [x] 3.1 Check owner delivery, read state, denied delivery, different pauses and stale state.
- [x] 3.2 Record the scenario results and update the compliance map.


## 4. Protect the selected goal through settlement

- [x] 4.1 Bind the conditional update to the selected goal and authenticated chat owner.
- [x] 4.2 Exercise changed ownership, replacement, revision changes and an allowed settlement.
