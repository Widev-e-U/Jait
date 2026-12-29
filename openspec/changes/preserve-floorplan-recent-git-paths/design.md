## Decisions

Use the existing project authorization and cancellation in the Floorplan tool and the scoped graph reader. Take the repository from the authorized project root. Do not select a working directory from graph metadata or search parent directories for a repository.

Read status from a verified local checkout through machine-readable Git paths. Preserve the exact path bytes until decoding, reject a path that cannot be represented without loss, and use the rename destination for card lookup. Keep Git metadata and worktree reads inside the authorized checkout. Skip status if checkout scope cannot be established. The operation must not invoke repository-provided commands, use the network, or refresh the Git index.

Match only exact project-relative paths to graph cards and retain entries without a matching card as unlinked changes. Keep the report bounded and honor cancellation. Leave the graph, caches, highlights, and existing query commands untouched.

Run the bundled reference and the managed gateway on the same offline fixture with Unicode, quotes, a literal arrow, a staged rename, and an ordinary path as a control.
