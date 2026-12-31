## Context

The mobile drawer and desktop sidebar both use the same list of pages. The registry currently filters every integration page by its connection status. Messenger hosts its own setup form, so filtering it removes the path to recovery.

## Decision

Keep the Messenger integration metadata and allow its page through the shared navigation filter in every connection state. Keep the existing saved-order merge, badge and routing code. This avoids separate mobile and desktop rules and keeps the catalogue's availability information accurate.

## Verification

Exercise all three connection states and the existing ordering rules. Open the mobile drawer without a Matrix session and confirm that Messenger opens the setup form. Use test data and leave real accounts untouched.
