## Decisions

Route a detail HEAD through the same skill lookup and installed-state check as GET. Axum omits the body. Apply the existing read middleware only to store routes that support reads. DELETE shares one resource with GET, so the middleware must continue to filter by method.

## Verification

Run the retired handlers offline with fake registry data, signed fixture credentials and action counters. In the isolated Rust binary use a loopback-only fake catalog. Check the upstream request paths, query and count, signed-in and anonymous responses and a missing record. Confirm the local skills directory stays unchanged. Keep the existing install and remove test as a separate regression using its disposable fixture.
