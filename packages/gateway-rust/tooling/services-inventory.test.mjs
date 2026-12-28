import { test } from 'node:test';
import assert from 'node:assert/strict';
import { dirname, join } from 'node:path';
import { fileURLToPath } from 'node:url';
import { backgroundInventory, backgroundSitesIn, walkGatewaySource } from './services-inventory.mjs';

const here = dirname(fileURLToPath(import.meta.url));
const gatewaySrc = join(here, '../../gateway/src');

test('finds setInterval, self re-arming timers, literal loops and index.ts starts, and not one-shot timers', () => {
  const sites = backgroundSitesIn(
    'services/x.ts',
    `
    class Poller {
      start() { this.timer = setInterval(() => this.poll(), 5000); }
      schedule() { setTimeout(() => this.schedule(), 1000); }
      once() { setTimeout(() => done(), 10); }
      drain() { while (true) { if (!next()) break; } }
    }
    `,
  );
  assert.deepEqual(
    sites.map((s) => [s.kind, s.key]),
    [
      ['setInterval', 'services/x.ts|Poller.start'],
      ['rearming-timeout', 'services/x.ts|Poller.schedule'],
      ['loop', 'services/x.ts|Poller.drain'],
    ],
  );
  const boot = backgroundSitesIn(
    'index.ts',
    'async function main() { primaryLink.start(); queueThing.startSomething(); el.startsWith("x"); }',
  );
  assert.deepEqual(boot.map((s) => s.callee), ['primaryLink.start', 'queueThing.startSomething']);
});

test('the reviewed inventory covers every background site in the real gateway source', () => {
  const { services, excluded } = backgroundInventory(walkGatewaySource(gatewaySrc));
  assert.equal(services.length, 41);
  assert.equal(new Set(services.map(service => service.name)).size, 41);
  const runner = services.find(service => service.name === 'agentResponsibilityRunner');
  assert.equal(runner.nodeSites.length, 1);
  assert.match(runner.nodeSites[0], /^services\/agent-runner\.ts:\d+ setInterval$/);
  const jobWatch = excluded.find(entry => entry.key === 'services/agent-runner.ts|AgentRunner.execute');
  assert.equal(jobWatch.sites.length, 1);
  assert.match(jobWatch.sites[0], /^services\/agent-runner\.ts:\d+ setInterval$/);
  assert.notEqual(jobWatch.sites[0], runner.nodeSites[0]);
  const usage = services.find((s) => s.name === 'chatUsageRefresh');
  assert.equal(usage.nodeSites.length, 3);
  assert.match(usage.nodeSites[0], /^server\.ts:\d+ startChatUsageRefresh$/);
  assert.match(usage.nodeSites[1], /^services\/chat-usage-refresh\.ts:\d+ setInterval$/);
  assert.match(usage.nodeSites[2], /^services\/chat-usage-refresh\.ts:\d+ while /);
  const calendar = services.find((s) => s.name === 'teamsCalendarAuthorization');
  assert.equal(calendar.nodeSites.length, 1);
  assert.match(calendar.nodeSites[0], /^server\.ts:\d+ deps\.calendarService\?\.startTeamsCalendar$/);
  const selfCheck = services.find((s) => s.name === 'personaSelfCheck');
  assert.equal(selfCheck.nodeSites.length, 2);
  assert.match(selfCheck.nodeSites[0], /^server\.ts:\d+ personaSelfCheck\?\.start$/);
  assert.match(selfCheck.nodeSites[1], /^services\/persona-self-check\.ts:\d+ setInterval$/);
  for (const name of ['orchestratorWorktreeSweep', 'orchestratorLeaseHeartbeat']) {
    assert.match(services.find((service) => service.name === name).nodeSites[0], /^services\/orchestration\/orchestrator\.ts:\d+ setInterval$/);
  }
  assert.deepEqual(services.find((s) => s.name === 'telegramLongPolling').nodeSites.map((site) => site.split(' ').at(1)), ['for', 'while']);
  assert.ok(services.find((s) => s.name === 'messengerConnection').nodeSites.some((site) => site.endsWith(' messenger.restore')));
  assert.match(services.find((s) => s.name === 'teamsWebhookListener').nodeSites[0], /^channels\/msteams\/connector\.ts:\d+ server\.listen$/);
  assert.match(services.find((s) => s.name === 'whatsappConnection').nodeSites[0], /^channels\/whatsapp\/connector\.ts:\d+ this\.buildSocket$/);
  assert.match(services.find((s) => s.name === 'mcpConfiguredConnections').nodeSites[0], /^index\.ts:\d+ mcpManager\.connectAll$/);
  assert.match(services.find((s) => s.name === 'utcpConfiguredConnections').nodeSites[0], /^index\.ts:\d+ utcpManager\.connectAll$/);
  assert.ok(excluded.some((e) => e.key === 'routes/team-chat.ts|registerTeamChatRoutes' && e.sites[0].includes('!service.isClosed()')));
  assert.match(services.find((s) => s.name === 'meetingJobs').nodeSites[0], /^routes\/meeting-recordings\.ts:\d+ jobs\.start$/);
  assert.match(services.find((s) => s.name === 'teamChatRecovery').nodeSites[0], /^routes\/team-chat\.ts:\d+ service\.recover$/);
  assert.match(services.find((s) => s.name === 'chatLoopRecovery').nodeSites[0], /^routes\/chat\.ts:\d+ wakeLoop$/);
  assert.match(services.find((s) => s.name === 'planRunRecovery').nodeSites[0], /^server\.ts:\d+ orchestration\.recoverAfterRestart$/);
  // The composition root's start call and the setInterval inside the service.
  assert.equal(services.find((s) => s.name === 'scheduler').nodeSites.length, 2);
  assert.equal(services.find((s) => s.name === 'primaryLink').nodeSites.length, 2);
  assert.ok(excluded.some((e) => e.key === 'routes/chat.ts|registerChatRoutes' && e.sites.length === 8));
});

test('an unreviewed background site in the real gateway source makes the inventory throw', () => {
  const files = walkGatewaySource(gatewaySrc);
  const withLoop = [...files, { path: 'services/new-loop.ts', text: 'class N { start() { setInterval(() => {}, 1); } }' }];
  assert.throws(() => backgroundInventory(withLoop), /unreviewed background site: services\/new-loop\.ts\|N\.start/);
  const withStart = files.map((f) =>
    f.path === 'index.ts' ? { ...f, text: `${f.text}\nasync function extra() { mystery.start(); }` } : f,
  );
  assert.throws(() => backgroundInventory(withStart), /unreviewed composition start: mystery\.start/);
  const withHook = [...files, { path: 'routes/new-ready.ts', text: 'app.addHook("onReady", async () => boot.start())' }];
  assert.throws(() => backgroundInventory(withHook), /unreviewed composition start: boot\.start/);
});


test('requires review for a new cancellation loop and for a removed delegated start', () => {
  const files = walkGatewaySource(gatewaySrc);
  const loop = { path: 'services/new-loop.ts', text: 'async function run(signal) { while (!signal.aborted) await poll(); }' };
  assert.throws(() => backgroundInventory([...files, loop]), /unreviewed background site: lifecycle-loop\|services\/new-loop\.ts\|run/);
  const withoutRestore = files.map((file) => file.path === 'routes/messenger.ts'
    ? { ...file, text: file.text.replace('messenger.restore();', '') }
    : file);
  assert.throws(() => backgroundInventory(withoutRestore), /routes\/messenger\.ts\|registerMessengerRoutes: expected 1, found 0/);
});
