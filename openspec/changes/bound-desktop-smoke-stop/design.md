## Design

After the existing graceful stop deadline, reuse the bounded termination helper. Read the cached exit status after termination succeeds so the zero-exit requirement still applies. If termination times out, return its error with the child still available to the caller.
