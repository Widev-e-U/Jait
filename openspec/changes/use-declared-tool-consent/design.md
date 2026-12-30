## Design

Resolve explicit profile rules first, including existing aliases. For a registered built-in with a declared consent level and risk, use that declaration when the profile has no entry. Keep inferred discovery metadata out of authorization decisions. Tools without either an explicit rule or a trusted declaration retain the existing unclassified-tool policy. Existing action-specific review, tool visibility, session ownership, and path controls still apply.

Use the declaration in the memory search definition in both gateways. Keep memory mutations subject to their existing approval requirements.
