## 1. Baseline

- [x] Record the default gateway build timings and current crate boundaries.

## 2. Implementation

- [x] Select the gateway executable in the repository gateway build command.
- [x] Extract an independent workspace package and preserve gateway callers.
- [x] Preserve the full build in native CI.
- [x] Include workspace crates in gateway snapshot and native review fingerprints.

## 3. Verification

- [x] Compare Cargo timings and verify the focused executable.
- [x] Run the extracted workspace package's tests.


## 4. Independent build tools

- [x] Move packaging and setup binaries into an independent workspace package.
- [x] Move the ACP and evaluation replay binaries to their owning packages.
- [x] Update callers, contract suites, and source mappings.
- [x] Compare Cargo unit graphs and verify the build tools and gateway.

## 5. Incremental local gateway rebuilds

- [ ] Measure memory and compile time on the 12 GiB host.
- [ ] Enable bounded incremental compilation for focused local gateway builds.
- [ ] Verify override handling, other workflows, rebuild timings and gateway health.
