Use the existing target, compiler guard and command queue. Under the lock, ask Cargo for the test executable without running it and copy it to a private disposable directory. Release admission before executing each filter. Cargo decides whether source, toolchain or settings require rebuilding. This avoids an independent cache key and still requires a short Cargo invocation per request.

Keep the experiment opt-in. Direct execution assumes native Linux tests without a custom target runner or dynamic library setup. Preserve the package working directory and bound execution. Remove scratch on completion. Disable by unsetting the option.

## Local trial
Run a focused batch with `JAIT_RUST_ISOLATE_FILTERS=1 bun run test:gateway:batch --lib FILTER`. Only the native library step opts in. Use ordinary commands for tests that require Cargo's runtime environment, custom runners, or exclusive access to shared fixtures. The queue stays locked during copying. Each test still gets its own Cargo freshness check and separate evidence.

Reproduce with `JAIT_FILTER_BENCHMARK=1 node --test --test-reporter=spec packages/gateway-rust/tooling/isolated-lib.test.mjs`. Three warm pairs of one-second tests in a tiny offline package took a median 2184 ms normally and 1484 ms with isolation. Median longer admission wait fell from 1042 ms to 140 ms. Copying a separate 518 MiB gateway executable took 591 to 946 ms per copy. Short tests can lose time. This does not measure full gateway throughput or shorten the initial compile.
