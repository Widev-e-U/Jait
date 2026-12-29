## Approach

Extend the authenticated offline build-and-view regression. Compare the full
escaped layout script in the generated and served pages with the vendored
asset, then check those pages' policy for its exact hash and same-origin-only
connections. Run the existing JavaScript builder in a separate container
with networking disabled to verify the reference output.
