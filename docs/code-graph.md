# Repository Code Graph

Jait can build a local structural knowledge graph for any local project and expose it in the project Architecture workspace and to agents.

## Runtime setup

Gateway startup provisions the pinned `graphifyy` release in an isolated virtual environment under `~/.jait/runtime/graphify/`. Code graph requests that need Graphify wait for provisioning to finish. Running `jait node` connects to an existing gateway and does not provision Graphify on the node.

To use Code Graph, install Python 3.10 or newer with `venv` and `pip` on the gateway host. Run `jait doctor` to diagnose provisioning failures.

Set `JAIT_GRAPHIFY_COMMAND` to use a validated external Graphify executable instead. Set `JAIT_GRAPHIFY_PYTHON` when Jait should create the managed environment with a non-default Python executable.

Remote-node projects are intentionally rejected by the gateway routes until graph execution is routed to the owning node.

## Architecture workspace

Open **Architecture** in Chat and choose **Floor plan** to explore the repository by subsystem, or **Code graph** to inspect Graphify symbols and relationships. Use **Enter fullscreen** to give the canvas the whole screen. **Exit fullscreen** returns to the editor.

The Architecture menu includes **Query code graph** for retrieving a compact subgraph with file and line references. Index and refresh actions are available from the menu for the current view.

The graph is stored under `~/.jait/data/code-graphs/` and its status, source revision, Graphify version, statistics, and GraphRAG stage are tracked in SQLite.

## Agent tools

The gateway registers these native tools:

- `codegraph.index`
- `codegraph.query`
- `codegraph.path`
- `codegraph.prepare_graphrag`
- `codegraph.status`

## GraphRAG stage

Graphify remains the canonical structural graph. The optional second stage exports stable GraphRAG-shaped entity, relationship, and text-unit JSONL datasets plus a manifest beside the graph cache.

This boundary keeps the Jait gateway lightweight and makes the external GraphRAG indexing/query runtime replaceable. The current integration prepares and tracks those datasets; it does not bundle Python, embeddings, an LLM, or the Microsoft GraphRAG CLI. A future runtime adapter can convert the staged datasets to GraphRAG's Parquet artifacts and execute global/local/DRIFT queries without changing the Graphify ingestion or UI contracts.
