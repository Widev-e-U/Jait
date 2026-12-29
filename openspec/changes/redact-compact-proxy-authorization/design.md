## Design

Match compact proxy authorization against the normalized field name in the audit copy. Keep the shared classifier and the OpenAPI query parameter filter unchanged. Continue redacting a copy of the input and retain existing header and identifier handling. This change uses no credentials, changes no execution input, and leaves manual writes under their existing guards.
