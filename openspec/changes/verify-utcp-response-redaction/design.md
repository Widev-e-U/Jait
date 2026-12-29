## Decision

After substituting the existing marker, check the resulting string for the same credential. A remaining match fails the redaction traversal and the caller withholds the response. The check applies to nested values, including arrays. Existing member-name and depth checks still apply. The authenticated vault lookup, consent, network policy and tool review remain outside this change.
