## Context
History uses core JSON contracts. Matrix depends on history. Keep host and account wiring in the gateway.

## Decisions
Re-export both modules. Preserve storage formats, protocol primitives, transaction boundaries and the terminal exception for missing turns. Keep fallback for absent tables. Compare Cargo timings by target, separating cached work.

## Risks
Changing test paths may hide regressions. Run isolated tests and check the gateway. Revert the module moves and imports together if needed.

## Source audit

Paths below are relative to packages/gateway-rust. The existing ten workspace libraries already include provider retries and process supervision. The main library still owns provider authentication, routing, and the OpenAI stream adapter. Moving the latter requires separating request configuration, usage accounting and cancellation from gateway-specific callbacks.

Messenger history and the Matrix runtime share data types and depend on core JSON contracts. They now build together without the service, which needs system cancellation and the tool port. Keep account access and network authorization in the host.

Preview planning (src/services/preview_runner.rs) and bounded log state (src/services/preview.rs) are good candidates for the next library. Leave process execution, network grants and origin authorization in the host. Browser candidate matching in src/runtime/browser_fast_click.rs can separate from confirmation. Recording still requires permission checks and the active preview in browser_record.rs.

## Library review

- Evaluate the Matrix SDK crypto component or vodozemac before extending custom Olm and Megolm handling. Require fixture interoperability, device trust validation and a reversible store migration first. The same four Matrix failures occurred in the December 25 gateway log (run-vrydoN) before extraction. No test was suppressed.
- The existing base64 dependency could replace the manual decoder in src/services/messenger_service.rs only after testing mixed alphabets, padding, whitespace and incomplete inputs. The current decoder skips padding anywhere.
- The percent-encoding dependency already in the lockfile could serve both URI encoders with distinct character sets. Messenger service preserves !*'() while history query encoding escapes them. Keep those semantics separate.
- Reuse the core ECMAScript whitespace predicate for history validation. Preview forwarding already uses Hyper, with gateway-specific origin and header checks. Keep those checks.

## Compatibility decisions

Keep chat_history_import. Offline registration in runtime/application.rs and normal history loading in runtime/chat_store.rs depend on it. Retirement needs an inventory of registered sessions and a verified conversion of owner-bound transcripts. Keep chat_projection for UI events and chat_recovery for interrupted work and active ACP context. Neither is migration-only. The experimental version 2 decoder in chat_store.rs has test callers only. Keep the fixtures separate from active version 1 replay until projection and clients support raw data.

## Timing evidence

Four December 27 Cargo reports in .jait/artifacts/gateway-rust-target/cargo-timings show how much work remained in the main target before extraction. Durations are seconds per compilation unit. A dash means no measured rebuild. Units can overlap.

| UTC report | Gateway library | Binary | Providers | Evaluation | DB | Execution | Core | Security | Code mode |
| --- | ---: | ---: | ---: | ---: | ---: | ---: | ---: | ---: | ---: |
| 02:39:46 | 158.35 | 10.01 | 4.36 | – | 0.37 | 0.48 | – | – | – |
| 02:46:15 | 229.08 | 11.87 | 4.78 | 3.00 | 2.31 | 1.99 | 0.71 | 0.43 | 0.36 |
| 02:56:51 | 76.03 | 6.01 | – | – | – | – | – | – | – |
| 03:01:40 | 49.89 | 4.22 | – | – | – | – | – | – | – |

On December 29 the isolated Messenger test build took 34.41 seconds including missing dependencies. After changing history validation, the incremental build took 2.16 seconds and tests took 2.59 seconds. Both runs passed 49 tests and failed the same four. These test profiles cannot establish end-to-end deployment latency. Measure queue wait, compilation, verification and restart separately on comparable deployments.

In Cargo report cargo-timing-20261229T182820076Z-7bd06e73c58600fe.html, Cargo reused 584 compilation units. Messenger took 2.06 seconds to compile and the gateway library test target took 349.94 seconds. The build waited 31 ms in the queue. All 28 chat storage tests passed in 17.90 seconds, including the cached and uncached stream checks. The gateway test target still dominates this run. Its build time cannot be compared directly with the earlier deployment builds.
