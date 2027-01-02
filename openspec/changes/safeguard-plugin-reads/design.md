## Decisions

Use the existing private read policy on the plugin router so a returned error has the same protection as a success. Apply it only to GET and HEAD and preserve explicit policies. Keep POST on the scan path distinct from reading a plugin called scan.

The web extension settings page reads the list with a session token and encodes plugin IDs. Preserve the signed-out denial, unknown-ID response and encoded scoped IDs. Never treat a read as a scan or an enable request.

## Verification

Run the reference handlers in a network-disabled container with a synthetic signed-in user and in-memory records. Exercise the isolated gateway binary with a disposable manifest and harmless sample configuration. Compare GET and HEAD for the list, item, configuration, missing entries and signed-out requests. Retain the original plugin lifecycle tests and use the existing inventory and migration checks.
