# Native request instruction retention verification

The three related OpenSpec changes passed strict validation in execution `7d054daa-645e-4f80-bd26-b43346628dc7`. The request projection change passed strict validation immediately before editing Rust in execution `cdb569e9-7f5f-4399-a2d8-da979f3bb731`.

The coordinator takes the prior position from the source-backed prompts returned by authorized native replay. It moves the position with checkpoint and request projection and supplies it to the native provider's tighter input budget. The positions are internal to the provider interface and do not enter the outbound request. Both paths can shorten evidence, remove old history and reduce tool schemas. The two original prompts retain their roles and contents. The existing authority check runs before every provider attempt. Provider-owned history still uses the original provider call and receives no extra prior position.

The first focused batch, execution `6a290fa8-c67f-45c8-bcf5-d2b2e5094390`, stopped at compilation because the loopback fixture's streaming response embedded unescaped JSON in a Rust string. The fixture now constructs its event with the JSON serializer. Rust formatting, whitespace checks and strict OpenSpec validation passed in `f9222ca9-1e89-40a7-99aa-0a7ceb8f5a90`.

The corrected focused batch is execution `2b945d63-a51d-4240-80b3-9d84184a8f2e` on terminal `term-01a2be03-3333-7ff6-ab26-b5bc0c76ffd3`. It includes coordinator sizing, provider-reported limits, denial when the protected prompts cannot fit, missing prompt positions, saved checkpoint replay and the earlier Plan Run checks. The provider projection is exercised through the native model fixture.

All 49 Rust scenarios passed in execution `2b945d63-a51d-4240-80b3-9d84184a8f2e` on terminal `term-01a2be03-3333-7ff6-ab26-b5bc0c76ffd3`. The retained log records zero failures. The terminal closed with no captured process exit code, so the next combined run will also record a clean tracked exit.
