## Decisions
Use the existing provider-specific status cache. A caller that times out or leaves must not cancel an active check or start a second one. A ready result may set the sign-in flag and availability. A timeout alone must never imply a failed login.

Start the wait budget before submitting a batch to the bounded worker stream. Waiting on later providers must not multiply that budget. Account and global discovery remain concurrent. Keep credential material out of shared snapshots, exclude unavailable providers from sign-in checks and recheck the selected adapter before returning the list.

## Verification
Compare an immediate result and a held response with the offline reference cache. Use a paused clock for bounded waiting, keep the existing ownership and login tests and exercise the real gateway with the unchanged offline commands. No live accounts or network access are required.
