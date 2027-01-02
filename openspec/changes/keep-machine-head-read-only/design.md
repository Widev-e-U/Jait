## Decisions

Give GET /api/machines a handler that authenticates using the request headers and reads only the signed-in user's overview. Axum also uses this handler for HEAD and suppresses the response body. Register the handler that parses enrollment and action bodies only for POST. Keep the existing size, content type and owner checks on writes.

## Verification

Record the typed client's method choices with an offline transport. Exercise HEAD without a body and with valid create and update bodies. Read back the owner's inventory after each attempt. Check that the same input succeeds with POST, that the saved version changes only on the explicit update and that actions still require POST. Keep the existing anonymous, second-user and stale-version denials.

The machine API has no matching handler in the retired gateway. These checks cover the client contract and the Rust behavior. They do not establish comparative credit.
