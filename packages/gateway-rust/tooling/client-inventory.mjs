import ts from 'typescript';
import { enclosingName } from './services-inventory.mjs';

// Lexical URL candidates only: strings, comments and partial expressions can match.
// This scan is a review aid and does not establish an HTTP method or runtime usage.
export function clientPathCandidates(source) {
  const paths = new Set();
  for (const match of source.matchAll(/\/api\/(?:\$\{[^}]*\}|[A-Za-z0-9_.\-/:%?=&])+/g)) {
    // A wildcard prefix in prose does not name a concrete endpoint.
    if (match[0].endsWith("/") && source[match.index + match[0].length] === "*") continue;
    const path = match[0].replace(/\$\{[^}]*\}/g, "{}")
      .split("?", 1)[0]
      .replace(/\/+$/, "");
    if (path) paths.add(path);
  }
  return [...paths].sort();
}

// Remove specific, reviewed non-request uses before deciding which lexical candidates
// need an HTTP row. The original scan still supplies the client-path review list.
// A new use of the same path outside these expressions remains a candidate.
const CLIENT_PATH_PREFIX_USES = new Map([
  ['apps/web/src/lib/version-watchdog.ts', [
    "pathname.startsWith('/api/dev-proxy/')",
    "pathname.startsWith('/api/dev-file/')",
  ]],
  ['apps/web/src/lib/chat-image-url.ts', ["trimmed.startsWith('/api/dev-proxy/')"]],
  ['packages/api-client/src/meeting-recordings.ts', ["fetchRequest('/api/meeting-recordings' + path,"]],
  ['packages/api-client/src/client.ts', ['this.jsonRequest("/api/security/findings/" + encodeURIComponent(id) +']],
]);

export function clientEndpointCandidates(path, source) {
  for (const prefixUse of CLIENT_PATH_PREFIX_USES.get(path) ?? []) {
    source = source.replaceAll(prefixUse, ' ');
  }
  return clientPathCandidates(source);
}

export function normalizeClientPath(path) {
  return path.replace(/:[A-Za-z_]\w*\??/g, "{}")
    .replace(/\{[^}/]*\}/g, "{}")
    .replace(/\*+/g, "{}")
    .replace(/\/+$/, "") || "/";
}

// Shape of a client candidate in normalizeClientPath's vocabulary. Adjacent placeholders form one
// dynamic segment, a placeholder glued to literal text (`/api/providers${query}`) is a suffix, and
// trailing punctuation is prose (`/api/chat:` in a comment). Literal text is kept as written.
export function clientRouteShape(candidate) {
  return candidate.replace(/[.:]+$/, "")
    .replace(/\{\}(?:\{\})+/g, "{}")
    .replace(/([^/{}])\{\}$/, "$1")
    .replace(/\/+$/, "") || "/";
}

// Routing semantics: a placeholder on either side matches any segment, and literals must agree. A client
// literal reaches a route parameter (`/api/security/findings` is served by `/api/security/:id`).
export function clientShapeMatchesRoute(shape, route) {
  const client = shape.split("/");
  const server = route.split("/");
  return client.length === server.length
    && client.every((segment, index) => segment === "{}" || server[index] === "{}" || segment === server[index]);
}

// Request paths. The lexical scan above keeps its rule, but it sees only /api literals, so a request whose path is computed
// or lacks /api (`${baseUrl}/surfaces`, this.request("/command")) is invisible to it. Each request call is read with the
// TypeScript compiler API: fetch, apiFetch, request and this.request, in the web, API-client, CLI and desktop sources.
// A path that is a string, or a template, whose literal text contains /api is literal, and the lexical scan covers it.
// Any other path is a non-literal request, and each one must appear in CLIENT_REQUEST_SITES with its count and the place
// its path is built, so no request path the lexical scan cannot see is taken on faith.
const REQUEST_FUNCTIONS = new Set(["fetch", "apiFetch", "request", "getJson"]);
const API_PATH = /\/api(?:\/|$)/;

export const approvalClient = "packages/gateway/bin/node-browser-approval.mjs";

export function clientRequestSites(path, text) {
  const kind = /\.tsx$/.test(path) ? ts.ScriptKind.TSX : ts.ScriptKind.TS;
  const sf = ts.createSourceFile(path, text, ts.ScriptTarget.Latest, true, kind);
  const sites = [];
  const visit = (node) => {
    if (ts.isCallExpression(node) && isRequestCallee(node.expression) && node.arguments.length > 0) {
      // The terminal wrapper takes (base, route, signal, options).
      const wrapped = path === approvalClient && ts.isIdentifier(node.expression) && node.expression.text === "request";
      const argument = node.arguments[wrapped ? 1 : 0];
      if (!argument) throw new Error(`missing terminal approval route in ${path}`);
      sites.push({
        key: `${path}|${enclosingName(node)}`,
        literal: isLiteralRequestPath(argument),
        expression: argument.getText(sf).slice(0, 120),
      });
    }
    ts.forEachChild(node, visit);
  };
  visit(sf);
  return sites;
}

function isRequestCallee(callee) {
  if (ts.isIdentifier(callee)) return REQUEST_FUNCTIONS.has(callee.text);
  return ts.isPropertyAccessExpression(callee) && callee.expression.kind === ts.SyntaxKind.ThisKeyword && callee.name.text === "request";
}

function isLiteralRequestPath(node) {
  if (ts.isStringLiteral(node) || ts.isNoSubstitutionTemplateLiteral(node)) return API_PATH.test(node.text);
  if (ts.isTemplateExpression(node)) {
    return [node.head.text, ...node.templateSpans.map((span) => span.literal.text)].some((text) => API_PATH.test(text));
  }
  return false;
}

// Every non-literal request call must be reviewed with its exact count. Literal calls need no entry.
export function reviewClientRequests(sites, table = CLIENT_REQUEST_SITES) {
  const counts = new Map();
  for (const site of sites) {
    if (!site.literal) counts.set(site.key, (counts.get(site.key) ?? 0) + 1);
  }
  const reviewed = new Map();
  for (const entry of table) {
    if (reviewed.has(entry.key)) throw new Error(`duplicate reviewed client request site ${entry.key}`);
    reviewed.set(entry.key, entry);
  }
  for (const [key, count] of counts) {
    const entry = reviewed.get(key);
    if (!entry) throw new Error(`unreviewed non-literal request path in ${key} (${count} call(s))`);
    if (entry.count !== count) throw new Error(`client request site ${key}: reviewed ${entry.count}, found ${count}`);
    if (entry.expressions) {
      const actual = sites.filter(site => !site.literal && site.key === key).map(site => site.expression);
      if (JSON.stringify(actual) !== JSON.stringify(entry.expressions)) {
        throw new Error(`client request site ${key}: the reviewed endpoint expressions changed`);
      }
    }
    if (entry.expression && !sites.some((site) => site.key === key && site.expression === entry.expression)) {
      throw new Error(`client request site ${key}: the reviewed endpoint expression changed`);
    }
  }
  for (const entry of table) {
    if (!counts.has(entry.key)) throw new Error(`client request site ${entry.key} is reviewed but absent`);
  }
  return table;
}

// Reviewed non-literal request calls: file|enclosing function, the number of such calls there, and where the path comes from.
// Health probes (/health) are gateway routes outside /api. A Matrix homeserver URL is not a gateway route at all.
export const CLIENT_REQUEST_SITES = [
  { key: approvalClient + "|request", count: 1, expression: "new URL(route, base)", reason: "Fetch forwards the reviewed terminal approval routes relative to the gateway base." },
  { key: approvalClient + "|savedBrowserApprovalIsActive", count: 1, expression: '"api/terminal-chat/auth/settings"', endpoint: "/api/terminal-chat/auth/settings", reason: "GET checks the saved terminal chat token." },
  { key: approvalClient + "|requestBrowserApproval", count: 2, expressions: ["route", "`${route}/${requestId}/poll`"], endpoint: "/api/nodes/pairing", pollEndpoint: "/api/nodes/pairing/{}/poll", reason: "POST creates the request, then POST polls its ID with the separate polling token." },
  { key: "apps/web/src/components/onboarding/NodePairingApproval.tsx|gatewayRequest", count: 1, expression: "path", endpoint: "/api/nodes/pairing/{}", reason: "Same-origin fetch forwards GET details and POST decisions for an encoded request ID, GET /api/auth/methods and POST /api/auth/oidc/start." },
  { key: "apps/web/src/components/app-shell/gateway-switch.tsx|GatewaySwitch", count: 2, expression: "url", reason: "GET status and POST switch target the local gateway supervisor under /_jait/gateway outside the backend API" },
  { key: "apps/web/src/components/settings/ToolApprovalsSettings.tsx|ToolApprovalsSettings", count: 1, reason: "GET uses approvalsUrl for /api/consent/tool-approvals" },
  { key: "apps/web/src/components/settings/ToolApprovalsSettings.tsx|ToolApprovalsSettings.changeApprovals", count: 1, reason: "POST and DELETE use /api/consent/tool-approvals, with an encoded tool name appended for individual deletion" },
  { key: "apps/web/src/lib/agents-api.ts|AgentsApi.closeProviderLoginTerminal", count: 1, reason: "loginTerminalUrl builds ${API_URL}/api/providers/{id}/auth/login/terminal/{terminalId} in this file; sent with DELETE" },
  { key: "apps/web/src/lib/agents-api.ts|AgentsApi.updateProviderLoginTerminal", count: 1, reason: "loginTerminalUrl builds ${API_URL}/api/providers/{id}/auth/login/terminal/{terminalId} in this file; POSTs keystrokes or cols/rows" },
  { key: "apps/web/src/components/debug/use-session-trajectory.ts|useSessionTrajectory", count: 1, reason: "loads history from /api/sessions/{}/trajectory with history=1" },
  { key: "apps/web/src/components/debug/use-session-trajectory.ts|useSessionTrajectory.connect", count: 1, reason: "reconnects to /api/sessions/{}/trajectory with the last log ID as the after query" },
  { key: "apps/web/src/components/app-shell/catalogue-graph.tsx|fetchCatalogue", count: 1, reason: "helper; callers in this file pass /api/tools and /api/skills" },
  { key: "apps/web/src/components/project/project-members.tsx|ProjectMembers.change", count: 1, reason: "forwards the project members endpoint or endpoint plus an encoded user ID from component handlers" },
  { key: "apps/web/src/components/project/project-members.tsx|ProjectMembers", count: 3, reason: "fetch forwards the helper URL; two request calls use the project members endpoint built in this component" },
  { key: "apps/web/src/App.tsx|App", count: 1, reason: "health probe of the configured gateway (${getApiUrl()}/health)" },
  { key: "apps/web/src/components/consent/action-card.tsx|consentFetch", count: 1, reason: "helper; the url it receives is ${GATEWAY}/api/consent/pending[/id] built in the caller" },
  { key: "apps/web/src/components/messenger/teams-connection-card.tsx|TeamsConnectionCard", count: 1, reason: "REAUTH_URL, the constant '/api/messenger/bridge-reauth/teams' in this file" },
  { key: "apps/web/src/components/network/machines/machine-panel.tsx|MachinePanel", count: 1, expression: "gateway + path", reason: "Sends the two machine routes to the gateway selected when the panel opened. Refuses a gateway change before sending credentials." },
  { key: "apps/web/src/components/network/service-checks.tsx|ServiceChecks.api", count: 1, reason: "helper; callers pass literal /api/security paths in this file" },
  { key: "apps/web/src/components/onboarding/DesktopGatewaySetup.tsx|DesktopGatewaySetup.apply", count: 1, reason: "health probe of the remote gateway the user entered (/health)" },
  { key: "apps/web/src/components/project/folder-picker-dialog.tsx|FolderPickerDialog", count: 2, reason: "url is ${API_URL}/api/filesystem/browse or /roots, built in the same function" },
  { key: "apps/web/src/components/project/project-panel.tsx|(top level)", count: 1, reason: "url is ${API_URL}/api/project/search, built in the same callback" },
  { key: "apps/web/src/components/project/project-panel.tsx|fetchRemoteDirEntries", count: 1, reason: "url is ${API_URL}/api/project/list, built in the same function" },
  { key: "apps/web/src/components/project/project-panel.tsx|remoteReadBackup", count: 1, reason: "url is ${API_URL}/api/project/backup, built in the same function" },
  { key: "apps/web/src/components/project/project-panel.tsx|remoteReadFile", count: 1, expression: "url", reason: "GET /api/project/read uses the encoded file path, optional image format and selected surface ID without an unscoped retry" },
  { key: "apps/web/src/components/project/project-panel.tsx|remoteStatFile", count: 1, reason: "url is ${API_URL}/api/project/stat, built in the same function" },
  { key: "apps/web/src/components/prompts/input-prompts.tsx|subscribePendingRequests", count: 1, reason: "shared stream reader for pending secret requests and pending user questions" },
  { key: "apps/web/src/components/settings/SkillProposalReview.tsx|ProjectProposals", count: 2, reason: "loads the list and selected proposal under /api/projects/{}/skill-proposals" },
  { key: "apps/web/src/components/settings/SkillProposalReview.tsx|ProjectProposals.resolve", count: 1, reason: "posts the apply or reject action on the selected project skill proposal" },
  { key: "apps/web/src/components/settings/SkillProposalReview.tsx|SkillProposalReview", count: 1, reason: "request helper adds the current gateway origin to project skill proposal paths" },
  { key: "apps/web/src/hooks/useChat.ts|useChat", count: 1, reason: "GET adds a callId query to /api/sessions/:sessionId/messages/:rowId/tool-call for a deferred transcript tool result" },
  { key: "apps/web/src/hooks/use-chat-history-navigation.ts|useChatHistoryNavigation", count: 1, reason: "adds pagination and search to /api/sessions/{}/messages" },
  { key: "apps/web/src/hooks/useGatewayConnection.ts|useGatewayConnection", count: 1, reason: "health probe of the gateway URL the user entered (/health)" },
  { key: "apps/web/src/hooks/useGatewayImage.ts|useGatewayImage", count: 1, reason: "source is the caller's image URL; only the gateway's /api/browser/screenshot path is fetched with auth" },
  { key: "apps/web/src/hooks/useGatewayReachable.ts|useGatewayReachable", count: 1, reason: "health probe (${getApiUrl()}/health)" },
  { key: "apps/web/src/hooks/useModelInfo.ts|useModelInfo", count: 1, reason: "health probe (${getApiUrl()}/health)" },
  { key: "apps/web/src/hooks/useProjects.ts|useProjects", count: 3, endpoint: "/api/sessions/{}/generate-title", expression: "`${url}/generate-title`", reason: "POST /api/projects/{id}/sessions or /api/sessions for creation. Session title uses POST /api/sessions/{id}/generate-title and PATCH /api/sessions/{id} for fallbackName." },
  { key: "apps/web/src/hooks/useUpdateChecker.ts|useUpdateChecker", count: 1, reason: "health probe (${apiUrl}/health)" },
  { key: "apps/web/src/lib/agent-control-api.ts|request", count: 1, reason: "helper; callers pass literal /api/agent-control paths in this file" },
  { key: "apps/web/src/lib/agents-api.ts|AgentsApi.attachAgentGithubAppInstallation", count: 1, reason: "githubAppPath builds ${API_URL}/api/agents/{id}/github-app in this file, plus a suffix" },
  { key: "apps/web/src/lib/agents-api.ts|AgentsApi.disconnectAgentGithubApp", count: 1, reason: "githubAppPath builds ${API_URL}/api/agents/{id}/github-app in this file" },
  { key: "apps/web/src/lib/agents-api.ts|AgentsApi.getAgentGithubApp", count: 1, reason: "githubAppPath builds ${API_URL}/api/agents/{id}/github-app in this file" },
  { key: "apps/web/src/lib/agents-api.ts|AgentsApi.getGithubIntake", count: 1, reason: "githubAppPath builds ${API_URL}/api/agents/{id}/github-app in this file, plus /intake" },
  { key: "apps/web/src/lib/agents-api.ts|AgentsApi.readProviderLoginTerminal", count: 1, reason: "loginTerminalUrl builds ${API_URL}/api/providers/{id}/auth/login/terminal/{terminalId} in this file; a ?cursor= query is appended here" },
  { key: "apps/web/src/lib/agents-api.ts|AgentsApi.saveAgentGithubAppManual", count: 1, reason: "githubAppPath builds ${API_URL}/api/agents/{id}/github-app in this file, plus /manual" },
  { key: "apps/web/src/lib/agents-api.ts|AgentsApi.saveGithubIntake", count: 1, reason: "githubAppPath builds ${API_URL}/api/agents/{id}/github-app in this file, plus /intake" },
  {
    key: "apps/web/src/lib/agents-api.ts|AgentsApi.startAgentGithubAppInstallation",
    count: 1,
    expression: "this.githubAppPath(agentId, '/installation-url')",
    endpoint: "/api/agents/{}/github-app/installation-url",
    reason: "githubAppPath builds the agent GitHub App URL; the browser selects installation-url when the gateway advertises stateful installation",
  },
  { key: "apps/web/src/lib/agents-api.ts|AgentsApi.startAgentGithubAppSetup", count: 1, reason: "githubAppPath builds ${API_URL}/api/agents/{id}/github-app in this file, plus /setup" },
  { key: "apps/web/src/lib/agents-api.ts|AgentsApi.testAgentGithubApp", count: 1, reason: "githubAppPath builds ${API_URL}/api/agents/{id}/github-app in this file, plus /test" },
  { key: "apps/web/src/lib/agents-api.ts|AgentsApi.verifyAgentGithubApp", count: 1, reason: "githubAppPath builds ${API_URL}/api/agents/{id}/github-app in this file, plus /verify" },
  { key: "apps/web/src/lib/api-fetch.ts|apiFetch", count: 1, reason: "wrapper; adds auth only to gateway /api/ URLs and forwards the caller's input" },
  {
    key: "apps/web/src/lib/chat-call-audio.ts|transcribeCallTurn",
    count: 1,
    expression: "getApiUrl() + '/api/voice/transcribe-audio'",
    endpoint: "/api/voice/transcribe-audio",
    reason: "POST sends one chat dictation turn and its session ID to the active gateway with bearer authentication.",
  },
  { key: "apps/web/src/lib/chat-prewarm.ts|prewarmChatSession", count: 1, reason: "request from the builder in this file: ${apiUrl}/api/chat/prewarm" },
  { key: "apps/web/src/lib/messenger/gateway-store.ts|GatewayMessengerStore.action", count: 1, reason: "request() suffix '/command' under /api/messenger" },
  { key: "apps/web/src/lib/messenger/gateway-store.ts|GatewayMessengerStore.attachmentBlob", count: 1, reason: "request() suffix '/media' under /api/messenger" },
  { key: "apps/web/src/lib/messenger/gateway-store.ts|GatewayMessengerStore.avatarBlob", count: 1, reason: "request() suffix '/media' under /api/messenger" },
  { key: "apps/web/src/lib/messenger/notification-avatar.ts|notificationSenderAvatarUrl", count: 1, reason: "fetch concatenates the configured gateway URL with the literal path for POST /api/messenger/notification-avatar" },
  { key: "apps/web/src/lib/messenger/gateway-store.ts|GatewayMessengerStore.browserNotificationImage", count: 1, reason: "fetch(getApiUrl() + '/api/messenger/notification-image'): a literal /api path, concatenated rather than templated, so POST /api/messenger/notification-image is read from this file" },
  { key: "apps/web/src/lib/messenger/gateway-store.ts|GatewayMessengerStore.connect", count: 1, reason: "request() empty suffix: the /api/messenger root" },
  { key: "apps/web/src/lib/messenger/gateway-store.ts|GatewayMessengerStore.disconnect", count: 1, reason: "request() empty suffix: the /api/messenger root" },
  { key: "apps/web/src/lib/messenger/gateway-store.ts|GatewayMessengerStore.react", count: 1, reason: "request() posts reaction toggles to '/command' under /api/messenger" },
  { key: "apps/web/src/lib/messenger/gateway-store.ts|GatewayMessengerStore.refreshRemote", count: 1, reason: "request() query suffix under /api/messenger" },
  { key: "apps/web/src/lib/messenger/gateway-store.ts|GatewayMessengerStore.refreshSearch", count: 1, reason: "request() suffix '/search?query=' under /api/messenger" },
  { key: "apps/web/src/lib/messenger/gateway-store.ts|GatewayMessengerStore.remove", count: 1, reason: "request() suffix '/command' under /api/messenger" },
  { key: "apps/web/src/lib/messenger/gateway-store.ts|GatewayMessengerStore.request", count: 1, reason: "helper; joins getApiUrl() + '/api/messenger' + path in this file" },
  { key: "apps/web/src/lib/messenger/gateway-store.ts|GatewayMessengerStore.restoreKeys", count: 1, reason: "request() suffix '/keys' under /api/messenger" },
  { key: "apps/web/src/lib/messenger/gateway-store.ts|GatewayMessengerStore.send", count: 1, reason: "request() suffix '/command' under /api/messenger" },
  { key: "apps/web/src/lib/messenger/gateway-store.ts|GatewayMessengerStore.sendAttachment", count: 1, reason: "request() suffix '/command' under /api/messenger" },
  { key: "apps/web/src/lib/messenger/gateway-store.ts|GatewayMessengerStore.setHidden", count: 1, reason: "request() suffix '/command' under /api/messenger" },
  { key: "apps/web/src/lib/messenger/store.ts|MessengerStore.avatarBlob", count: 1, reason: "Matrix homeserver media URL from mxcUrlToHttp; not a gateway route" },
  { key: "apps/web/src/lib/messenger/store.ts|MessengerStore.fetchAttachmentBlob", count: 1, reason: "Matrix homeserver attachment URL; not a gateway route" },
  { key: "apps/web/src/lib/pull-requests-api.ts|comment", count: 1, reason: "repoPath suffix; repoPath builds /api/repos/{id}/pull-requests in this file" },
  { key: "apps/web/src/lib/pull-requests-api.ts|diff", count: 1, reason: "repoPath suffix; repoPath builds /api/repos/{id}/pull-requests in this file" },
  { key: "apps/web/src/lib/pull-requests-api.ts|get", count: 1, reason: "repoPath suffix; repoPath builds /api/repos/{id}/pull-requests in this file" },
  { key: "apps/web/src/lib/pull-requests-api.ts|list", count: 1, reason: "repoPath with a query suffix; repoPath builds /api/repos/{id}/pull-requests in this file" },
  { key: "apps/web/src/lib/pull-requests-api.ts|merge", count: 1, reason: "repoPath suffix; repoPath builds /api/repos/{id}/pull-requests in this file" },
  { key: "apps/web/src/lib/pull-requests-api.ts|request", count: 1, reason: "helper; callers pass repoPath paths built in this file" },
  { key: "apps/web/src/lib/pull-requests-api.ts|resolveConflicts", count: 1, reason: "repoPath suffix; repoPath builds /api/repos/{id}/pull-requests in this file" },
  { key: "apps/web/src/lib/pull-requests-api.ts|review", count: 1, reason: "repoPath suffix; repoPath builds /api/repos/{id}/pull-requests in this file" },
  { key: "apps/web/src/lib/pull-requests-api.ts|update", count: 1, reason: "repoPath suffix; repoPath builds /api/repos/{id}/pull-requests in this file" },
  { key: "apps/web/src/lib/team-chat-api.ts|(top level)", count: 3, reason: "'/api/team-rooms/' + id, with a query or /messages suffix, or the same path with method DELETE, in the same expression" },
  { key: "apps/web/src/lib/team-chat-api.ts|request", count: 1, reason: "helper; callers pass literal /api/team-rooms paths in this file" },
  { key: "apps/web/src/lib/terminal-snapshot.ts|loadTerminalSnapshot", count: 1, reason: "getApiUrl() + '/api/terminals' in the same expression" },
  { key: "apps/web/src/lib/usage-summary-store.ts|refreshUsageSummary", count: 4, reason: "local request(mode, profileId) sends GET /api/provider-usage/summary with refresh=0 for snapshots, refresh=1 for a live summary, or refresh=force and profileId for per-profile refresh" },
  { key: "apps/web/src/lib/version-watchdog.ts|currentBuildStamp", count: 1, reason: "the web origin's own root document for the build stamp; not a gateway route" },
  { key: "apps/web/src/lib/meeting-recording.ts|(top level)", count: 1, reason: "forwards the API client’s /api/meeting-recordings paths to the configured gateway" },
  { key: "packages/api-client/src/client.ts|JaitClient", count: 1, reason: "forwards the API client meeting recording paths to the configured gateway" },
  { key: "packages/api-client/src/client.ts|JaitClient.jsonRequest", count: 1, reason: "helper for security, session and thread endpoints built in this file with encoded IDs" },
  { key: "packages/api-client/src/client.ts|JaitClient.health", count: 1, reason: "health probe (${baseUrl}/health)" },
  { key: "packages/api-client/src/agent-machines.ts|createMachineApi", count: 4, expressions: Array(4).fill("actionPath"), reason: "Check, cancellation, maintenance and display use the fixed /api/machines/actions endpoint." },
  { key: "packages/api-client/src/meeting-recordings.ts|createMeetingRecordingApi", count: 22, reason: "request adds /api/meeting-recordings to speaker profile, settings, preview, recording job, meeting note, ask, and attachment paths" },
  { key: "packages/cli/src/commands/resources.ts|runCronList", count: 1, reason: "GET ${baseUrl}/jobs from the gateway root; the Node gateway serves no /jobs route (see the report)" },
  { key: "packages/cli/src/commands/resources.ts|runSurfacesList", count: 1, reason: "GET ${baseUrl}/surfaces from the gateway root; the Node gateway serves no /surfaces route (see the report)" },
  { key: "packages/cli/src/lib/chat-gateway.ts|ChatGateway.createSession", count: 1, endpoint: "/api/sessions", expression: "\"api/sessions\"", reason: "POST starts a terminal chat with project context" },
  { key: "packages/cli/src/lib/chat-gateway.ts|ChatGateway.checkSessionAccess", count: 1, endpoint: "/api/sessions/{}", expression: "`api/sessions/${sessionId}`", reason: "GET reads a session before the CLI attaches" },
  { key: "packages/cli/src/lib/chat-gateway.ts|ChatGateway.listPendingApprovals", count: 1, endpoint: "/api/consent/pending/{}", expression: "`api/consent/pending/${sessionId}`", reason: "GET pending approvals for a session" },
  { key: "packages/cli/src/lib/chat-gateway.ts|ChatGateway.decideApproval", count: 1, endpoint: "/api/consent/{}/{}", expression: "`api/consent/${requestId}/${action}`", reason: "POST approve or reject for a pending request" },
  { key: "packages/cli/src/lib/chat-gateway.ts|ChatGateway.listPendingQuestions", count: 1, endpoint: "/api/user-questions/requests", expression: "`api/user-questions/requests?${query}`", reason: "GET unanswered questions for a session" },
  { key: "packages/cli/src/lib/chat-gateway.ts|ChatGateway.submitQuestion", count: 1, endpoint: "/api/user-questions/requests/{}/submit", expression: "`api/user-questions/requests/${requestId}/submit`", reason: "POST answers to a pending question" },
  { key: "packages/cli/src/lib/chat-gateway.ts|ChatGateway.cancelQuestion", count: 1, endpoint: "/api/user-questions/requests/{}/cancel", expression: "`api/user-questions/requests/${requestId}/cancel`", reason: "POST cancellation of a pending question" },
  { key: "packages/cli/src/lib/chat-gateway.ts|ChatGateway.getSessionMessages", count: 1, endpoint: "/api/sessions/{}/messages", expression: "`api/sessions/${sessionId}/messages?limit=${clamped}`", reason: "GET loads up to 100 messages when resuming terminal chat" },
  { key: "packages/cli/src/lib/chat-gateway.ts|ChatGateway.waitForSelection", count: 1, scopedEndpoint: "/api/terminal-chat/sessions/{}", expression: "`api/sessions/${sessionId}?after=${revision}`", reason: "GET waits for a selection change on a paired terminal session" },
  { key: "packages/cli/src/lib/chat-gateway.ts|ChatGateway.updateSessionSelection", count: 1, endpoint: "/api/sessions/{}", expression: "`api/sessions/${sessionId}`", reason: "PATCH saves the active provider and model" },
  { key: "packages/cli/src/lib/chat-gateway.ts|ChatGateway.listSessions", count: 1, endpoint: "/api/sessions", scopedEndpoint: "/api/terminal-chat/sessions", expression: "`api/sessions?${query}`", reason: "GET lists active sessions with limit 1–50 and projectPath for scoped node chats with a project" },
  { key: "packages/cli/src/lib/chat-gateway.ts|ChatGateway.getUserSettings", count: 1, endpoint: "/api/auth/settings", expression: "\"api/auth/settings\"", reason: "GET reads user chat defaults" },
  { key: "packages/cli/src/lib/chat-gateway.ts|ChatGateway.listProviders", count: 1, endpoint: "/api/providers", expression: "path", reason: "GET selects the provider catalog with an optional fresh query" },
  { key: "packages/cli/src/lib/chat-gateway.ts|ChatGateway.listModels", count: 1, endpoint: "/api/providers/{}/models", expression: "`api/providers/${encodeURIComponent(providerId)}/models${query}`", reason: "GET lists models for the selected provider" },
  { key: "packages/cli/src/lib/chat-gateway.ts|ChatGateway.checkProjectScope", count: 1, endpoint: "/api/projects/{}", expression: "`api/projects/${session.projectId}`", reason: "GET confirms the saved session belongs to the requested folder and node" },
  { key: "packages/cli/src/lib/chat-gateway.ts|ChatGateway.cancel", count: 1, endpoint: "/api/chat/cancel", expression: "\"api/chat/cancel\"", reason: "POST cancels the running chat turn" },
  { key: "packages/cli/src/lib/chat-gateway.ts|ChatGateway.availableSkills", count: 1, endpoint: "/api/skills", expression: "\"api/skills\"", reason: "GET lists skills for terminal chat" },
  { key: "packages/cli/src/lib/chat-gateway.ts|ChatGateway.send", count: 1, endpoint: "/api/chat", expression: "\"api/chat\"", reason: "POST streams the chat turn" },
  { key: "packages/cli/src/lib/chat-gateway.ts|ChatGateway.request", count: 1, reason: "request resolves the session, skill list, chat, or cancellation path supplied by callers in this file against the configured gateway origin" },
  { key: "packages/cli/src/lib/doctor.ts|checkPort", count: 1, reason: "health probe of the local gateway port (/health)" },
  { key: "packages/cli/src/lib/http.ts|getJson", count: 1, reason: "helper; callers in resources.ts build the URL, and this file's fetch(url) is the only send" },
];
