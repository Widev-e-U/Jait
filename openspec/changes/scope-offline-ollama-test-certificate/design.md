## Decisions

Choose the exact suite and test before copying the certificate. Compare the copy with the frozen source digest. Bind this one non-executable file at the expected manifest path, without adding environment variables, mounting a directory or allowing external network access.

## Risks

Trust material must stay local to the loopback test. Verify neighboring tests see no certificate and changed content fails before the process starts.
