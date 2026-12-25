// Background services of the Node gateway, read with the TypeScript compiler API. A background site is a call the
// composition root (index.ts and server.ts) or a Fastify readiness hook makes that starts work, a setInterval, a setTimeout that
// re-arms its own enclosing method, or a loop that is infinite or checks cancellation or service closure.
// The scan also pins reviewed listener and connector start calls that delegate their event loops to libraries.
// Each site is reviewed as a service or has an explicit exclusion. An unlisted site or stale count throws.
import { readdirSync, readFileSync, statSync } from 'node:fs';
import { join, relative } from 'node:path';
import ts from 'typescript';
import { parseTs } from './ws-inventory.mjs';

// The nearest enclosing named function or method, qualified by its class when it has one.
export function enclosingName(node) {
  const names = [];
  for (let p = node.parent; p; p = p.parent) {
    if ((ts.isMethodDeclaration(p) || ts.isFunctionDeclaration(p)) && p.name) names.unshift(p.name.getText());
    else if (ts.isClassDeclaration(p) && p.name) names.unshift(p.name.getText());
    else if (
      ts.isVariableDeclaration(p) &&
      ts.isIdentifier(p.name) &&
      p.initializer &&
      (ts.isArrowFunction(p.initializer) || ts.isFunctionExpression(p.initializer))
    ) {
      names.unshift(p.name.text);
    }
  }
  return names.slice(-2).join('.') || '(top level)';
}

const lineOf = (sf, node) => sf.getLineAndCharacterOfPosition(node.getStart(sf)).line + 1;
// startsWith is excluded by the lowercase letter after "start". Composition files are the entrypoint and the server
// builder: a start-like call in either must be reviewed, since neither may start work the table does not know about.
const START_CALL = /^(start|start[A-Z]\w*|watch|queue[A-Z]\w*Recovery|recoverAfterRestart)$/;
function inReadinessHook(node) {
  for (let parent = node.parent; parent; parent = parent.parent) {
    if (!ts.isArrowFunction(parent) && !ts.isFunctionExpression(parent)) continue;
    const hook = parent.parent;
    return ts.isCallExpression(hook) && ts.isPropertyAccessExpression(hook.expression)
      && hook.expression.name.text === 'addHook' && hook.arguments[1] === parent
      && ts.isStringLiteral(hook.arguments[0]) && hook.arguments[0].text === 'onReady';
  }
  return false;
}

const READY_CALL = /^(?:recover|wakeLoop)$/;
const COMPOSITION_FILES = new Set(['index.ts', 'server.ts']);
const COMPOSITION_LIFECYCLE_CALL = /^(connectAll|syncAndLoad|ensureGraphifyRuntime|scheduleDatabaseRetention)$/;
const DELEGATED_STARTS = new Map([
  ['index.ts', new Set(['browserSandboxManager.cleanupBrowserSandboxes'])],
  ['routes/messenger.ts', new Set(['messenger.restore'])],
  ['routes/threads.ts', new Set(['threadService.queueRestartRecovery'])],
  ['channels/msteams/connector.ts', new Set(['server.listen'])],
  ['channels/whatsapp/connector.ts', new Set(['this.buildSocket'])],
]);

// A setTimeout whose callback calls the method that contains it re-arms itself, so it is a loop.
function rearms(call, sf) {
  const owner = enclosingName(call).split('.').pop();
  const callback = call.arguments[0];
  if (!callback || owner === '(top level)') return false;
  let found = false;
  const look = (node) => {
    if (found) return;
    if (ts.isCallExpression(node) && [`this.${owner}`, owner].includes(node.expression.getText(sf))) found = true;
    else ts.forEachChild(node, look);
  };
  look(callback);
  return found;
}

// Every background site in one gateway source file.
export function backgroundSitesIn(path, text) {
  const sf = parseTs(path, text);
  const sites = [];
  const add = (kind, callee, node) =>
    sites.push({ kind, callee, file: path, line: lineOf(sf, node), key: `${path}|${enclosingName(node)}` });
  const visit = (node) => {
    if (ts.isCallExpression(node)) {
      const callee = node.expression.getText(sf);
      const method = ts.isPropertyAccessExpression(node.expression) ? node.expression.name.text : callee;
      if (COMPOSITION_FILES.has(path) && (START_CALL.test(method) || COMPOSITION_LIFECYCLE_CALL.test(method))) {
        add('composition-start', callee, node);
      }
      if (DELEGATED_STARTS.get(path)?.has(callee)) add('delegated-start', callee, node);
      if ((START_CALL.test(method) || READY_CALL.test(method)) && inReadinessHook(node)) add('ready-start', callee, node);
      if (callee === 'setInterval') add('setInterval', callee, node);
      if (callee === 'setTimeout' && rearms(node, sf)) add('rearming-timeout', callee, node);
    }
    const condition = ts.isWhileStatement(node) || ts.isDoStatement(node) ? node.expression
      : ts.isForStatement(node) ? node.condition : undefined;
    if (condition) {
      const expression = condition.getText(sf);
      const loop = ts.tokenToString(node.getFirstToken(sf).kind);
      if (expression === 'true') add('loop', `${loop} (true)`, node);
      else if (/\b(?:aborted|isClosed)\b/.test(expression)) add('lifecycle-loop', `${loop} (${expression})`, node);
    }
    if (ts.isForStatement(node) && !node.initializer && !node.condition && !node.incrementor) add('loop', 'for (;;)', node);
    ts.forEachChild(node, visit);
  };
  visit(sf);
  return sites;
}

// Every non-test .ts file under the gateway source root, with its path relative to that root.
export function walkGatewaySource(root) {
  const out = [];
  const visit = (dir) => {
    for (const name of readdirSync(dir)) {
      if (name === 'node_modules' || name === 'dist') continue;
      const p = join(dir, name);
      if (statSync(p).isDirectory()) visit(p);
      else if (/\.(?:[cm]?ts|tsx)$/.test(name) && !/\.(?:test|spec|d)\.(?:[cm]?ts|tsx)$/.test(name)) out.push({ path: relative(root, p), text: readFileSync(p, 'utf8') });
    }
  };
  visit(root);
  return out;
}

// Composition-root and readiness-hook starts: callee text, expected sites, and the service started.
const COMPOSITION_STARTS = [
  ['primaryLink.start', 2, 'primaryLink'],
  ['emailService.startInboxRefresh', 1, 'emailInboxRefresh'],
  ['projectWatcher.watch', 1, 'projectWatcher'],
  ['scheduler.start', 1, 'scheduler'],
  ['jobs.start', 1, 'meetingJobs'],
  ['orchestration.recoverAfterRestart', 1, 'planRunRecovery'],
  ['startChatUsageRefresh', 1, 'chatUsageRefresh'],
  ['personaSelfCheck?.start', 1, 'personaSelfCheck'],
  ['deps.calendarService?.startTeamsCalendar', 1, 'teamsCalendarAuthorization'],
  ['service.recover', 1, 'teamChatRecovery'],
  ['wakeLoop', 1, 'chatLoopRecovery'],
  ['threadReviewSync.start', 1, 'threadReviewSync'],
  ['ws.start', 1, 'wsHub'],
  ['scheduleDatabaseRetention', 1, 'databaseRetention'],
  ['diskJanitor.start', 1, 'diskJanitor'],
  ['jaitProvider.startSandboxMaintenance', 1, 'sandboxMaintenance'],
  ['channelManager.startEnabled', 1, 'channelAutoStart'],
  ['mcpManager.connectAll', 1, 'mcpConfiguredConnections'],
  ['utcpManager.connectAll', 1, 'utcpConfiguredConnections'],
  ['pluginManager.syncAndLoad', 1, 'pluginBootstrap'],
  ['ensureGraphifyRuntime', 1, 'graphifyBootstrap'],
];

// setInterval sites and self re-arming timers, keyed by file and enclosing function. `services` lists the services of
// the sites in source order. A key with `reason` instead is a per-request or per-tool timer, reviewed as not a service.
const TIMER_SITES = [
  { key: 'routes/team-chat.ts|registerTeamChatRoutes', reason: 'checks role and delivery state during one general assignment and clears the interval when the turn ends' },
  { key: 'services/agent-runner.ts|AgentRunner.start', services: ['agentResponsibilityRunner'] },
  { key: 'services/agent-runner.ts|AgentRunner.execute', reason: 'rechecks authorization and lease ownership for one responsibility and clears the interval when the work ends' },
  { key: 'meetings/endpoints.ts|MeetingEndpoints.json', reason: 'per-request response reader with a byte limit and cleanup' },
  { key: 'routes/plan-runs-crash.fixture.ts|(top level)', reason: 'test-only child process stays alive until the restart regression kills it' },
  { key: 'index.ts|main', services: ['previewBrowserUrlRefresh', 'terminalReaper', 'browserReaper'] },
  { key: 'server.ts|createServer', services: ['messengerBridgeStatusProbe'] },
  { key: 'routes/providers.ts|watchProviderLogin.check', reason: 'polls a single provider login until authenticated or the ten-minute deadline' },
  { key: 'services/chat-usage-refresh.ts|startChatUsageRefresh', services: ['chatUsageRefresh'] },
  { key: 'services/persona-self-check.ts|PersonaSelfCheck.start', services: ['personaSelfCheck'] },
  { key: 'services/messenger-service.ts|Connection.scheduleTypingExpiry', reason: 'clears ephemeral typing indicators as they expire while a connection is active' },
  { key: 'providers/jait-provider.ts|JaitProvider.startSandboxMaintenance', services: ['sandboxMaintenance'] },
  { key: 'providers/session-idle.ts|CliSessionIdleTracker.watch', services: ['cliSessionIdleReaper'] },
  { key: 'routes/browser-devtools.ts|registerBrowserDevToolsRoutes', services: ['browserDevtoolsGrantCleanup'] },
  { key: 'services/execution-sessions.ts|ExecutionSessions', services: ['threadRecoverySweep'] },
  { key: 'scheduler/service.ts|SchedulerService.start', services: ['scheduler'] },
  { key: 'services/bridge-reauth.ts|TeamsReauthService.start', services: ['teamsReauthFlowPoll'] },
  { key: 'services/database-retention-scheduler.ts|scheduleDatabaseRetention.schedule', services: ['databaseRetention'] },
  { key: 'services/disk-janitor.ts|start.tick', services: ['diskJanitor'] },
  { key: 'services/email/service.ts|EmailService.startInboxRefresh', services: ['emailInboxRefresh'] },
  { key: 'services/messenger-service.ts|Connection.start', services: ['messengerConnection'] },
  { key: 'services/messenger-service.ts|Connection.startPresenceTimer', services: ['messengerPresence'] },
  { key: 'services/orchestration/orchestrator.ts|OrchestrationService.startStandby', services: ['orchestratorStandby'] },
  { key: 'services/orchestration/orchestrator.ts|OrchestrationService.startSweep', services: ['orchestratorWorktreeSweep'] },
  { key: 'services/orchestration/orchestrator.ts|OrchestrationService.startHeartbeat', services: ['orchestratorLeaseHeartbeat'] },
  { key: 'services/provider-updates.ts|ProviderUpdateService.start', services: ['providerUpdateChecks'] },
  { key: 'services/thread-review-sync.ts|ThreadReviewSyncService.start', services: ['threadReviewSync'] },
  { key: 'ws.ts|WsControlPlane.start', services: ['wsHub'] },
  { key: 'channels/telegram/connector.ts|TelegramConnector.startTyping', reason: 'typing indicator while one chat reply is pending' },
  { key: 'routes/browser-devtools.ts|registerBrowserDevToolsRoutes.upgrade', reason: 'validity check on one devtools transport, cleared with that transport' },
  { key: 'routes/chat.ts|registerChatRoutes', count: 8, reason: 'per-stream SSE keepalive, heartbeat and access rechecks, cleared on stream close' },
  { key: 'routes/mcp-server.ts|registerMcpRoutes', count: 2, reason: 'keepalive on one MCP connection' },
  { key: 'routes/floorplan.ts|registerFloorplanRoutes', reason: 'keep-alive pings for one floorplan SSE response, cleared when the request closes' },
  { key: 'tools/browser-handoff.ts|createBrowserHandoffTool.wait', reason: 'poll inside one browser handoff tool call' },
  { key: 'tools/terminal-tools.ts|executeInTerminal', reason: 'poll inside one terminal tool execution' },
];

// Loop and delegated lifecycle sites, keyed like timers.
const LIFECYCLE_SITES = [
  { key: 'index.ts|main', kind: 'delegated-start', services: ['browserSandboxBootCleanup'] },
  { key: 'index.ts|main.reapBrowserResources', kind: 'delegated-start', reason: 'work already counted by the browser reaper timer' },
  { key: 'channels/msteams/connector.ts|MSTeamsConnector.start', kind: 'delegated-start', services: ['teamsWebhookListener'] },
  { key: 'channels/whatsapp/connector.ts|WhatsAppConnector.connect', kind: 'delegated-start', services: ['whatsappConnection'] },
  { key: 'routes/messenger.ts|registerMessengerRoutes', kind: 'delegated-start', services: ['messengerConnection'] },
  { key: 'routes/threads.ts|registerThreadRoutes', kind: 'delegated-start', services: ['threadRestartRecovery'] },
];

const LOOP_SITES = [
  { key: 'channels/telegram/connector.ts|TelegramConnector.retryConnect', kind: 'lifecycle-loop', services: ['telegramLongPolling'] },
  { key: 'channels/telegram/connector.ts|TelegramConnector.pollLoop', kind: 'lifecycle-loop', services: ['telegramLongPolling'] },
  { key: 'services/chat-usage-refresh.ts|refreshChatUsage', kind: 'lifecycle-loop', services: ['chatUsageRefresh'] },
  { key: 'evaluation/agent-eval.ts|runEvaluation', kind: 'lifecycle-loop', reason: 'isolated evaluation runner cancelled by the evaluation job' },
  { key: 'routes/chat.ts|registerChatRoutes', kind: 'lifecycle-loop', reason: 'bridge for one SSE response, cancelled on disconnect' },
  { key: 'routes/team-chat.ts|registerTeamChatRoutes', kind: 'lifecycle-loop', count: 2, reason: 'team delivery dispatch retries (bounded) and completion wait, scoped to one delivery and closed with the service' },
  { key: 'tools/thread-tools.ts|createThreadControlTool.waitForThreadCompletion', kind: 'lifecycle-loop', reason: 'waits for one thread tool call, bounded by deadline and cancellation' },
  { key: 'index.ts|listenWithRetryOnConflict', reason: 'startup bind retry, bounded by maxWaitMs' },
  { key: 'routes/threads.ts|registerThreadRoutes.drainQueuedThreadMessages', reason: 'drains one session queue until it is empty' },
  { key: 'services/email/connection.ts|discoverMailSettings', reason: 'reads one HTTP response body' },
  { key: 'services/email/outlook.ts|OutlookClient.downloadAttachment', reason: 'reads one attachment response body with a size limit and cancellation' },
  { key: 'services/git-forge.ts|GitHubForge.prFileDiffsViaApi', reason: 'pages through one pull request request' },
  { key: 'services/git.ts|mapWithConcurrency', reason: 'worker loop bounded by the item list' },
  { key: 'services/messenger-service.ts|SafeMatrixClient.doRequest', reason: 'reads one HTTP response body' },
  { key: 'services/preview-runner.ts|detectPackageManager', reason: 'walks up to the filesystem root' },
  { key: 'services/subscription-usage-fetchers.ts|fetchOllamaSettingsUsage', reason: 'reads one HTTP response body' },
  { key: 'providers/acp-provider.ts|parseCodeModeObjectLiteral.skipTrivia', reason: 'skips whitespace and comments in one literal input, advancing the index' },
  { key: 'providers/acp-provider.ts|parseCodeModeObjectLiteral.parseString', reason: 'parses one string literal in one input, failing at end of input' },
  { key: 'providers/acp-provider.ts|parseCodeModeObjectLiteral.parseTemplate', reason: 'parses one template literal in one input, failing at end of input' },
  { key: 'providers/acp-provider.ts|parseCodeModeObjectLiteral.parseObject', reason: 'parses one object literal in one input, failing on unexpected input' },
  { key: 'providers/acp-provider.ts|parseCodeModeObjectLiteral.parseArray', reason: 'parses one array literal in one input, failing on unexpected input' },
  { key: 'providers/acp-provider.ts|AcpProvider.sendTurn', reason: 'bounded provider retry loop inside one agent turn, aborts when the turn is interrupted or the session closes' },
  { key: 'providers/provider-retry.ts|waitForProviderRetry', reason: 'abort-aware backoff sleep inside one agent turn, returns early when the turn stops' },
  { key: 'tools/agent-loop.ts|parseOllamaStream', reason: 'parses one provider stream' },
  { key: 'tools/agent-loop.ts|parseOpenAIStream', reason: 'parses one provider stream' },
];

// Each service: its kind and a lexical hint for Rust source. A hint match is a hint only, never a wired service.
export const SERVICES = {
  agentResponsibilityRunner: { kind: 'service', hint: /agent_responsibility_runner/i },
  primaryLink: { kind: 'service', hint: /primary_link/i },
  threadRestartRecovery: { kind: 'boot-task', hint: /recover_interrupted|restart_recovery/i },
  emailInboxRefresh: { kind: 'service', hint: /inbox_refresh|email.*refresh/i },
  projectWatcher: { kind: 'service', hint: /project_watch/i },
  scheduler: { kind: 'service', hint: /scheduler/i },
  meetingJobs: { kind: 'service', hint: /MeetingWorker/ },
  planRunRecovery: { kind: 'boot-task', hint: /PlanRunStore\(&database\)\s*\.recover_interrupted/ },
  chatUsageRefresh: { kind: 'service', hint: /chat_usage_history::refresh_batch/ },
  personaSelfCheck: { kind: 'service', hint: /persona_self_check/i },
  teamChatRecovery: { kind: 'service', hint: /team_chat.*recover/i },
  chatLoopRecovery: { kind: 'service', hint: /chat_loop.*recover/i },
  threadReviewSync: { kind: 'service', hint: /thread_review_sync|review_sync/i },
  wsHub: { kind: 'service', hint: /ws_hub|WsHub/ },
  databaseRetention: { kind: 'service', hint: /retention/i },
  diskJanitor: { kind: 'service', hint: /janitor/i },
  sandboxMaintenance: { kind: 'service', hint: /sandbox.*maint|maint.*sandbox/i },
  channelAutoStart: { kind: 'service', hint: /channel.*(start|enabled)|auto_?start/i },
  telegramLongPolling: { kind: 'service', hint: /telegram.*(poll|dispatch)|(?:poll|dispatch).*telegram/i },
  teamsWebhookListener: { kind: 'service', hint: /teams.*(listener|webhook)|(?:listener|webhook).*teams/i },
  whatsappConnection: { kind: 'service', hint: /whatsapp.*(connect|socket)|(?:connect|socket).*whatsapp/i },
  mcpConfiguredConnections: { kind: 'service', hint: /mcp.*connect/i },
  utcpConfiguredConnections: { kind: 'service', hint: /utcp.*connect/i },
  pluginBootstrap: { kind: 'boot-task', hint: /plugin.*(sync|load)/i },
  graphifyBootstrap: { kind: 'boot-task', hint: /ensure_graphify_runtime/i },
  browserSandboxBootCleanup: { kind: 'boot-task', hint: /cleanup_browser_sandbox/i },
  terminalReaper: { kind: 'service', hint: /reaper|idle_reap/i },
  messengerBridgeStatusProbe: { kind: 'service', hint: /check_bridge_status/ },
  previewBrowserUrlRefresh: { kind: 'service', hint: /\brefresh_viewer\b/ },
  browserReaper: { kind: 'service', hint: /browser.*reap|reap.*browser/i },
  browserDevtoolsGrantCleanup: { kind: 'service', hint: /devtools.*grant|grant.*expir/i },
  threadRecoverySweep: { kind: 'service', hint: /recover_interrupted|interrupted_thread/i },
  cliSessionIdleReaper: { kind: 'service', hint: /session_idle|idle_reap/i },
  messengerConnection: { kind: 'service', hint: /messenger.*(sync|reconnect)|matrix.*(sync|reconnect)/i },
  messengerPresence: { kind: 'service', hint: /presence/i },
  orchestratorStandby: { kind: 'service', hint: /standby/i },
  orchestratorWorktreeSweep: { kind: 'service', hint: /sweep_worktrees|worktree_sweep/i },
  orchestratorLeaseHeartbeat: { kind: 'service', hint: /lease_heartbeat|heartbeat.*lease/i },
  providerUpdateChecks: { kind: 'service', hint: /provider_update|update_check/i },
  teamsCalendarAuthorization: { kind: 'service', hint: /teams_calendar_authorization/i },
  teamsReauthFlowPoll: { kind: 'flow-poll', hint: /reauth/i },
};

const push = (map, key, value) => {
  if (!map.has(key)) map.set(key, []);
  map.get(key).push(value);
};

// The reviewed background inventory for the gateway source files. Throws on any site the tables do not cover.
export function backgroundInventory(files) {
  const byCallee = new Map();
  const byKey = new Map();
  for (const file of files) {
    for (const site of backgroundSitesIn(file.path, file.text)) {
      if (site.kind === 'composition-start' || site.kind === 'ready-start') {
        push(byCallee, site.callee, site);
      } else if (site.kind === 'lifecycle-loop' || site.kind === 'delegated-start') {
        push(byKey, `${site.kind}|${site.key}`, site);
      } else {
        push(byKey, site.key, site);
      }
    }
  }
  const services = new Map();
  const addSite = (name, site) => {
    if (!SERVICES[name]) throw new Error(`service ${name} is not declared in SERVICES`);
    if (!services.has(name)) services.set(name, { name, ...SERVICES[name], nodeSites: [] });
    services.get(name).nodeSites.push(`${site.file}:${site.line} ${site.callee}`);
  };
  for (const [callee, expected, name] of COMPOSITION_STARTS) {
    const found = byCallee.get(callee) ?? [];
    if (found.length !== expected) throw new Error(`startup ${callee}: expected ${expected} site(s), found ${found.length}`);
    byCallee.delete(callee);
    for (const site of found) addSite(name, site);
  }
  if (byCallee.size) throw new Error(`unreviewed composition start: ${[...byCallee.keys()].join(', ')}`);

  const excluded = [];
  for (const entry of [...TIMER_SITES, ...LOOP_SITES, ...LIFECYCLE_SITES]) {
    const reviewKey = entry.kind ? `${entry.kind}|${entry.key}` : entry.key;
    const found = byKey.get(reviewKey) ?? [];
    const expected = entry.services?.length ?? entry.count ?? 1;
    if (found.length !== expected) throw new Error(`background site ${entry.key}: expected ${expected}, found ${found.length}`);
    byKey.delete(reviewKey);
    if (entry.services) {
      found.forEach((site, i) => addSite(entry.services[i], site));
    } else {
      excluded.push({ key: entry.key, sites: found.map((site) => `${site.file}:${site.line} ${site.callee}`), reason: entry.reason });
    }
  }
  if (byKey.size) throw new Error(`unreviewed background site: ${[...byKey.keys()].join(', ')}`);
  return { services: [...services.values()], excluded };
}
