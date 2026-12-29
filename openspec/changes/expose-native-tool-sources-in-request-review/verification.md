# Native tool source review verification

Strict OpenSpec validation passed before the source edit in execution `94f844f9-d8ca-44c6-8d52-eb8ad22b3a61`. Formatting, whitespace and strict validation passed after implementation in execution `87b93b84-4d04-40ca-9a4a-fa031aad384f`.

Direct inspection found that the active turn attaches original length to the trusted tool identity after the journal append succeeds. The replay window derives the length from the same model-facing message and discards its source when that message leaves the window. Tool references, extent and estimated token contribution are assembled from final projected tool messages. No raw arguments, response text or diagnostic fields are added to the transport. Review reads the diagnostics only after checking ownership, and shared chat frames use a conversational allowlist which excludes diagnostics. Reopening original evidence uses the existing exact attempt lookup.

The combined Rust verification is execution `a66fe3d9-cdc8-45bf-902b-292558984ae0` on terminal `term-01a2be0f-4319-7a5d-9932-0dbc67e0219d`. It includes full and resized native requests against a local provider, omitted and forged sources, retained exact lookup, bounded diagnostics, owner review and shared frame filtering alongside the usage-label rerun. All ten checks passed.
