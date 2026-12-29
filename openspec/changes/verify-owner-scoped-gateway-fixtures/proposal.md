## Why

Three offline assertions no longer describe their own setup. The node test creates a second owner account. The provider test gives another account its own Ollama cookie. The secret test tries to submit a missing value to a nonexistent request.

## What Changes

Check each user's exact provider set before and after registration changes, isolate the saved session from the later empty-profile check, and check request visibility before empty-value validation. Keep all existing isolation and validation requirements. Record offline reference responses first.

## Impact

Only integration tests change. Do not change production error ordering, client contracts, access controls, protected ledgers, networking or the validation gates.
