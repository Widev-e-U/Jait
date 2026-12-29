## Context

The ACP process owner already multiplexes control traffic and a bounded receiver. Chat awaits each transaction before reading again. The existing text batch sink commits before publishing and detaches lagging live subscribers for replay.

## Decisions

Keep one provider owner and one ordered write in flight per turn. Poll the writer alongside intake and consent decisions. Preserve the immediate first delta, group only consecutive text of the same kind and never batch across controls. Keep the existing per-event authority and quota checks in restricted streams. Drain accepted work before successful completion or transport reuse.

Charge pending updates by count and bytes. Use a private, automatically removed spill file only on pressure. Cap the backlog and time without completed writes. Fail locally on full storage, I/O errors or a stuck writer. Keep the committed prefix, cancel outstanding work and never retry a local delivery failure. Show a new consent prompt after its record commits, including thread activity. Continue answering outstanding requests during later writes. A queue is temporary and does not provide crash recovery. The turn coordinator checks the response budget before sending text. It advances the partial reply saved on failure or cancellation only after the ordered sink acknowledges that text.

Measure high water, spilled bytes and elapsed time on the delivery path. Separate database worker wait from transaction and publication time. Log counts and timings without provider payloads. Keep the live replay path independent of provider intake.

## Limits and diagnosis

A write can contain up to 64 consecutive text updates or 64 KiB of text. Larger individual events retain the existing stream bounds. Each writer holds one active page and a pending page of up to 256 events or 256 KiB. A full pending page goes to an anonymous file in the gateway state directory. A single oversized update goes straight to spill when queued. Cap pending encoded bytes at 16 MiB and limit spill to 32 files per turn. The active page, the completed answer and the transport have separate bounds.

A completed write starts a fresh 60-second allowance for the next write. New input never restarts that clock. File operations have a separate two-second limit. Error handling discards uncommitted pages and closes the provider session. The owner still limits a consumer that stops taking updates entirely. Its three-second allowance now resets when delivery advances.

For delays of at least 250 ms, compare the ACP writer's slowest batch and backlog with the store's worker wait, transaction start, transaction duration and publication time. Check for transport or owner pressure and live replay separately. A gap between updates alone cannot identify which stage stalled.

## Consent verification

Ordinary worker threads start with autonomous provider permissions. The binary fixture waits for an active session, then the owner switches that session to supervised mode before the fake provider requests permission. This exercises the saved approval and stop paths without changing the thread defaults.
