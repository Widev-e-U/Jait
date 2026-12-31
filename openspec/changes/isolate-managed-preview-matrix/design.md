## Approach

Use the existing image ID and isolated command. Stage the system Python executable, standard modules loaded by its known imports and linked libraries in disposable storage. Check provenance and hashes and reject drift. Mount the frozen helper read-only at the compiled path. Use the existing short private disposable mount for sockets.

## Risks

Interpreter dependencies vary by host. Fail closed on missing dependencies or changed files. No downloads, host Docker socket, host interpreter directories or writable host binds. Removing the case-specific setup restores previous behavior.
