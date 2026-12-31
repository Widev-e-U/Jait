## ADDED Requirements

### Requirement: Real ESM loading for confined JavaScript plugins
The Rust gateway SHALL load enabled JavaScript plugins from their confined file path after verifying the entry file digest against the admitted file handle, preserving Node module resolution and `import.meta.url`.

#### Scenario: Plugin imports from local node_modules and relative files
- **WHEN** an enabled JS plugin imports packages from its own `node_modules` directory, imports sibling relative ESM modules, or resolves files relative to `import.meta.url`
- **THEN** activation succeeds and registers the plugin's contributed tools with their descriptions, parameter schemas, risk, consent level, and discovery metadata

#### Scenario: Entry file changes between admission and worker import
- **WHEN** the entry file bytes read by the worker do not match the SHA-256 digest pinned from the admitted file descriptor
- **THEN** the worker refuses to import the module and activation fails without publishing any tools

#### Scenario: Plugin logs to stdout during setup or execution
- **WHEN** plugin code writes via `console.log` or `process.stdout.write`
- **THEN** the output is redirected away from the RPC channel and does not corrupt plugin setup or tool execution

### Requirement: Live plugin tool publication, execution, and disposal
The Rust gateway SHALL expose tools contributed by enabled plugins to authorized owner sessions across native chat, Jait MCP, and HTTP tool routes, execute them through the plugin's live worker under existing consent enforcement, and revoke and dispose them on unload or shutdown.

#### Scenario: Owner discovers and calls a plugin tool across chat, MCP, and HTTP tools
- **WHEN** a plugin is enabled and contributes executable tools
- **THEN** the gateway owner sees those tools in `/api/tools`, `/mcp` (`tools/list`, `tools.search`, `tools.list`, `tools.execute`), and native chat discovery
- **AND** invoking a tool executes the plugin's `execute(input, toolContext)` handler and returns its structured result through `ConsentAwareExecutor`
- **AND** non-owner users do not see or execute plugin tools

#### Scenario: Plugin updates or reads live config
- **WHEN** plugin config is updated via `/api/plugins/:id/config` or `ctx.setConfig(...)`
- **THEN** subsequent `ctx.getConfig()` calls inside the active plugin observe the updated config and changes persist in SQLite

#### Scenario: Plugin tool name collides with a built-in or another plugin
- **WHEN** a plugin declares a tool matching a reserved prefix (`mcp.`, `utcp.`), a built-in tool, another plugin's tool, or a conflicting normalized alias
- **THEN** registration fails atomically and exposes zero tools from that plugin

#### Scenario: Plugin is disabled, uninstalled, or the gateway shuts down
- **WHEN** a plugin is disabled, uninstalled, or the gateway shuts down
- **THEN** its published tools are immediately revoked from discovery and execution
- **AND** its `dispose()` hook is invoked and its worker process group is terminated and reaped
