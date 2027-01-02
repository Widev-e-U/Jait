## Decisions

The runner owns the newly created copies while the disposable directory lock
is held. Remove only files checked in the last verification of the same batch,
after the verified report has been written. Compare file identities again
through the private directory handle before unlinking by name. Do not follow
links, remove trees or derive paths from a report. A change to the set of files,
a pin or an unsafe directory defers cleanup. A cleanup error must not turn a
completed test into a failure.

Keep ordinary project retention conservative. Check access before removing
mixed-owner output. For processes whose files cannot be inspected, require
the expected system manager identity or the restricted document worker's
parent and fixed roots. Other inspection failures still stop deletion.

## Verification

Exercise passing and failing batches in temporary directories, using the
real report writer and test fixtures. Check changed files, links, pins,
preserved evidence, inaccessible processes and mixed ownership. Verify
disk availability independently of file sizes because releases share files.
