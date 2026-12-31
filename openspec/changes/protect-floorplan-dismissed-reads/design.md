## Decisions

Apply the response policy to the read methods before adding the write methods to the route. The read middleware covers the handler's success and error responses while preserving Axum's HEAD response handling.

## Verification

Compare all eight isolated reference responses with the Rust binary fixture. Verify both private-event exclusions and rerun every existing review affected by changes to the route or binary test. Limit comparative credit to cache policy.
