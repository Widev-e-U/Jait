## Context

The 19-case replay took 29.6 seconds with four workers. Gateway tests spend most of their time waiting for a build or compiling. Two verification loops share one checkout with unrelated edits.

## Decisions

Use each existing runner once per compatible group and keep one heavy compile at a time. Review library filters against the passing test names and run isolated contracts by full name. Take an exclusive lock on a named frozen lane. Validate the manifest and copy executables under the build lock. Release that lock before running independent cases with separate read-only containers, private writable test directories and individual logs. Reassemble results in request order. Start expensive cases early. Limit workers on smaller machines. Report changed review rows before closeout and reject mismatched inputs. Leave full gates and review records under their existing owners.

## Rollout and risks

Keep the original smoke cases available. Fall back to one worker for constrained hosts. Do not refresh another run's lane, import a test result into coverage or publish changes from a concurrent loop. Verify the deployment against the managed gateway between batches.

The command monitor already depends on the execution package's completion extraction. Move the monitor into that package with a compatibility re-export at its existing path. Use the same narrowly matched library-test cache selection as provider tests. Keep all other Cargo invocations on the existing path.
