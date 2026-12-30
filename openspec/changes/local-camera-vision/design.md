Use a shared isolated Python worker with gateway-owned cancellation. Keep model assets outside projects. Require per-operation interactive approval. Limit support to Linux capture metadata and trusted preinstalled runtimes.

The binary test runner already checks files that Rust embeds from outside its workspace. Add the camera worker and its JSON definitions to that list so verification covers the code in the compiled gateway.
