## Decisions
Use valid_loader alongside plain_get in snapshot after checking the matching ID, uniqueness and owner. This compares the nested template name with the exact ID without consulting the vault or network. A display name is separate. Keep cancellation, directory identity, owner revalidation and whole-record equality under the commit lock. Do not repair malformed rows.
