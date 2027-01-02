## Why

Axum delivers a request for pull request headers to the GET handler. The handler currently chooses the write service for any method other than GET. On the detail resource that can lead to edit processing. The list, details and diff can also contain private repository data.

## What Changes

Route HEAD through the same read service as GET, require PATCH before editing a pull request and prevent storage of all three read responses. Keep comments, reviews, merges and conflict resolution on their original methods.

## Impact

Keep authentication, repository ownership, destination consent, cancellation, limits and existing action results. No real GitHub access is needed for this change.
