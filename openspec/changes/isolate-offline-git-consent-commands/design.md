## Context

Both consent tests build real local repositories. One uses a simulated GitHub client and the other intercepts Git fetch, pull and push.

## Decisions

Choose a separate command directory for each case and check the compiled script bytes before passing the directory to the gateway. Use the private home for receipt files and the existing link to the local Git program. Keep command selection independent of the owner and repository under test. Never fall through to real network operations for simulated fetch, pull or push.

## Risks

A command mounted without its correct case could affect an unrelated test. Verify exact suite and test matches, digest failures, off-by-one names and absence from the controls. Require the HTTPS-only protocol argument, consent logs, simulated owner token checks and stdin capture.
