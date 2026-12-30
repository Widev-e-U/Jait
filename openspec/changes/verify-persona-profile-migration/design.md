## Design

Seed two owners and their paused profiles in a disposable schema version 103 database. Start the Rust gateway against that database. Check the migration record and stored rows, then sign in as each owner and read the profiles through the normal HTTP route. Keep the existing migration and reference fixtures intact.
