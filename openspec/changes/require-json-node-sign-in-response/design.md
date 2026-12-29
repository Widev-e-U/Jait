## Decision

Check the response headers after the HTTP status check and before reading the body. Compare the media type case-insensitively and allow parameters. Reject missing or repeated content types using the existing invalid-token diagnostic.
