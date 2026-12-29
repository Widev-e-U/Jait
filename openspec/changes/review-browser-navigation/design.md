## Context

Browser URL opens share the navigation effect. General session grants can skip the normal review.

## Goals / Non-Goals

Bind review to each navigation while preserving URL-free reads, cancellation, policy and the managed preview boundary.

## Decisions

Use individual consent and retain runtime origin, sharing and privacy checks. Reject unsupported destinations with actionable guidance without disclosing session state.

## Risks / Trade-offs

Repeated navigation needs repeated decisions. Inspection without a URL remains available.
