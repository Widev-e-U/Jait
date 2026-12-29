## Context

A 37-suite review requested the build lock 38 times. The three-minute limit for a suite could expire before a single test started.

## Goals

Keep the command lock through the last shared test executable, including when another build queues. Retain the heavy compiler guard. Keep diagnostic logs and fail closed for interrupted or incomplete runs. Reduce the amount of Rust compiled for independent checks.

## Decisions

Use Cargo's current JSON artifact stream to match all requested test targets. Share process cleanup with the existing contract runner. Start the timeout separately for each executable and keep the two test threads, working directory, pinned Bun runtime and exact test output checks. Do not retry failed assertions or apply coverage automatically.

Use a separate locked manifest for the two audit commands with a checkout-specific build target and independent admission. Share the existing source files so ordinary full contract tests still exercise both binaries. Preserve report paths, arguments and exits.

Move the usage service modules and accompanying data into the providers package, retaining module exports for the gateway. Update ledger paths only. Keep the public surface limited to the required integration points.

## Risks and verification

An incomplete Cargo stream, an unrelated executable or stale evidence could yield an incorrect result. Test rejection before running, timeout handling, contention and exact case matching. Check audit outputs with the existing runner and the isolated package. Measure warm runs separately from first compilation and record interference. Verify provider unit tests and gateway integration. Reverting the runner and module changes restores the previous build graph.

## Measurements

On the development host, an eight-suite Rust fixture used the same target, test cases and two build jobs for both runners. The original code came from `666a02157`. After one warmup, alternating the order across three pairs gave median wall times of 1.325 s and 0.289 s. The previous runner entered the queue nine times. The revised runner entered once. This measures the cost of invoking Cargo and the runner for short tests.

For the real coverage inventory after a gateway edit, the old command took 318.84 s including 141.67 s waiting for admission and 174 s rebuilding. The isolated package had already been compiled and took 2.38 s. Both produced identical report bytes and failed on the same three team-chat source changes. The two lockfiles contain 561 and 36 packages respectively, including development and platform dependencies.

With the gateway lock held in a separate test checkout, the original commands both timed out after five seconds. The new coverage and interface commands finished in 2.48 s and 0.41 s. A separate consistent fixture passed both checks, failed both strict gates with pending work, and rejected changed source. Production release optimization settings are unchanged.

The first full review with the revised runner took 505.65 s. It waited 119.24 s for one admission, compiled in 3m57s and ran 37 suites in 144.94 s. All 254 required cases passed and the source fingerprints matched. The earlier 92-minute review covered the same suites but only 252 case names matched exactly and queue conditions differed. It reported 50 passes and 204 failures, including 193 cases whose suites timed out before admission. The controlled fixture above isolates the effect of batching.

The final warm review took 143.66 s. It acquired the build lock once after 9 ms. Cargo checked the cached targets in 0.55 s and the 37 suites ran for 139.30 s combined, about 97% of elapsed time. All 254 required cases passed and the reviewed sources stayed unchanged. A competing gateway build can still delay the initial lock acquisition. The two full runs used different cache and queue conditions, so their difference does not measure a compiler speedup.

Warm provider tests spent 383.37 s waiting for gateway admission, then completed in under one second. With the new lock and a busy gateway queue in a controlled test, the original runner timed out at three seconds. The isolated provider target took 78.03 s to populate and the 35 usage tests took a median of 0.59 s across three warm runs, including startup. All 138 provider library tests passed together. The additional provider and audit caches used 376 MiB and 51 MiB on this checkout.

In alternating warm runs with three measured pairs, median time after admission fell from 2.85 to 2.51 seconds for coverage and 0.77 to 0.40 seconds for interfaces. The reports, diagnostics and exit behavior matched.
