## Design

Keep the six suite and test pairs explicit in Python. The build worker accepts only the corresponding additional Cargo targets. Preserve exact test selection, immutable executable copies, source checks and the network-disabled container. Map application_mounts to an ephemeral mounts directory under the project artifact root. The other five use the existing disposable directory. No host database or service is required.

## Verification

Exercise each pair, unexpected names and mount isolation. Run the six cases on the warm offline runner. Keep migration checks independent.
