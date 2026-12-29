# HTTP question ownership verification

Strict OpenSpec validation passed before the runtime edit in execution `d9b11788-a778-4de1-b03b-d65a93ff3ed7`. Formatting and whitespace checks passed in `44583a6d-ca31-4571-a912-f86c8204d332`.

The mounted HTTP handler derives the caller from authentication and passes the same explicit owner for listings, answers and cancellation. The registry checks resolution ownership while its pending lock still protects the entry and removes it before notifying observers and waiters. An unowned request follows the existing unavailable response. A foreign-owned request follows the existing forbidden response. The separate API-key and internal question operations retain their original resolution policy. The existing WebSocket pending snapshot retains its independent session ownership checks.

Execution `2b7533ac-d1cf-4da7-acd4-dbc0b9a7588b` on terminal `term-01a2be44-57b5-7f92-aac9-dc05d3768d74` passed 11 checks. The mounted question routes covered owner and session-filtered listings, foreign and ownerless denial, at-most-once answers, cancellation and internal cleanup. The mounted API-key test covered the separate secret request contract. Three WebSocket tests covered snapshot scope and live delivery with owner, session denial and revocation. Six resumable registry tests covered detached notifications, concurrent waiters, late answers and denied collection.

The follow-up [question reconnect batch](../order-question-reconnect-snapshots/verification.md) ran the two direct question tool checks with the corrected module filter. Both passed, covering foreign-owner denial and cleanup when the tool call is dropped.
