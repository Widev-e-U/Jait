## Decisions
Apply plain_get to the matching saved row. It already checks enabled state, vault mappings and template shape and rejects embedded discovery fields by presence. Keep owner and duplicate checks, cancellation, snapshot equality and unrelated rows intact. Leave approvedToolDigest semantics unchanged.
