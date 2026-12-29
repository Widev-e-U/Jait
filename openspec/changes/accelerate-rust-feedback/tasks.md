## 1. Local builds
- [x] 1.1 Resolve stable refresh names, measure reuse and test snapshot safeguards.
- [x] 1.2 Extract node command and prompt packages and update source mappings.
- [x] 1.3 Route isolated library tests through a dedicated lock and target.
- [x] 1.4 Reproduce and correct unnecessary waits with the inherited compiler guard.
- [x] 1.5 Cover embedded inputs outside the Rust workspace in the matrix hashes.
- [x] 1.6 Verify that a focused test target cannot link to the regular build target.

## 2. Verification
- [x] 2.1 Verify the focused packages, assets and queue selection.
- [x] 2.2 Measure independent cold builds, a primed dependency cache and repeated edits.
- [ ] 2.3 Verify the gateway integration, document the commands and record limitations.
