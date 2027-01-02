## Evidence

With a cleared environment, the gateway's Linux runtime searches /bin and /usr/bin. A probe using that runtime in the same pinned container failed to resolve node. Running /usr/local/bin/node there succeeded. Node's own child-process lookup in the Alpine image behaves differently.

## Decisions

Use the existing checked fixture copier. Verify source and copied bytes against the frozen manifest and require private executable permissions. Bind the launcher at /usr/bin/node read-only in the exact case. Its only action is to exec the image's Node with the original arguments. It cannot replace plugin setup with a fabricated result.

Keep the selected image, network isolation, read-only filesystem, unprivileged user, no-exec scratch directories, bounded runtime and output integrity checks. Do not mount a host Node binary, package directory or home. Keep the existing case and every assertion unchanged.

## Verification

Exercise the reference loader with a synthetic setup marker in a disposable, offline filesystem. Check that the isolated Rust test performs discovery without execution and writes its marker only after enabling. Test tampering and scope with the runner's command builder. This environmental correction carries no comparative credit.
