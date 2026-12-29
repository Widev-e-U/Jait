## Decision

Decode the saved connection only after the private-file check. Propagate a fixed error when decoding fails so the command does not print file contents. A missing file still permits normal setup. Preserve the existing schema, including the optional node name and acceptance of extra fields from older clients.
