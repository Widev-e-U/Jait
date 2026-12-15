# Retired architecture HTTP endpoint

Floor plans replaced the architecture workspace. The `gateway_rust_architecture_http`
contract checks that authenticated GET and PUT requests return 404 on both the
TypeScript and Rust gateways and that no diagram file is created. The native
binary test also checks that a linked file outside the project stays private.
