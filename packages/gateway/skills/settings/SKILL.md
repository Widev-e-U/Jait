---
name: settings
description: "Jait account settings, providers, models, connected integrations, tool preferences and credential setup."
---

# Settings

1. Call `jait.catalog` with the user's goal and use `tools.search` to check the available controls. Resolve the current account and scope. For a setting available only in the interface, give the supported setup link and explain what remains.
2. Use `settings.get` when available to check the current preference, selected provider or integration status. Share only relevant non-sensitive fields. A configured provider may still lack access to a requested operation.
3. Use `settings.update` for authorized changes only. Check the live schema for the supported fields. Preserve omitted values. `disabledTools` and `backendInstances` replace entire lists, so read and merge carefully. `config` accepts individual overrides and `null` clears one. Respect owner checks and required approvals for access mode and sandbox changes.
4. Use a supported private credential prompt or setup page. Pass `credential` with the field name or `backendCredential` with the instance ID in a separate call. Never ask for secrets in chat or put secret values in arguments or logs. Clear a credential only on explicit request.
5. Read back the changed fields and check any available connection status. Distinguish saved settings from successful authentication. Report denied or partial changes accurately and link to the affected setting using `destinationLinks` or the catalog.
