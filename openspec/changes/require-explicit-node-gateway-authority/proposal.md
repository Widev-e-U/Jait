## Why

The node connector can accept a malformed gateway address after the URL parser repairs a missing authority delimiter or removes an empty user-info marker. Validate the authority the user entered before choosing a credential destination.

## What changes

Reject node gateway URLs with an empty authority or any user-info delimiter in the authority. Preserve scheme-less addresses, host and port syntax, IPv6, and the existing subpath and scheme rules.
