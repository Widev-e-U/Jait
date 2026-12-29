## Why

After a delivery finishes, its room history can retain a blocked entry. Rust treats that history as current work during every periodic check. It also lacks the project branch used for active team goals, so checks for assigned project providers never reach their workspace.

## What Changes

Use live execution state for busy checks. Restore evidence from active project goals and saved adaptive rules. Admit eligible work through supervised project threads. Retain the private runner restrictions. Preserve the coordinator's existing permission limits on goal follow-ups.

## Impact

Rust scheduling, project thread admission and goal coordination change. An additive migration stores pending project reviews. Stored history, subscriptions, provider settings and user interfaces stay unchanged.

## Project events and timed follow-ups

A scheduled review can miss an important handoff for half an hour. Record relevant changes durably for the responsible person. Combine overlapping signals and let the existing decision step choose whether to act, wait for a change, or check again later. Use current assignment outcomes to reconcile stale team notes.
