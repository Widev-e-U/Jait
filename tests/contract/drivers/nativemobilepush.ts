import { generateKeyPairSync } from 'node:crypto';
import { openDatabase, migrateDatabase } from '../../../packages/gateway/src/db/index.ts';
import { MobilePushService } from '../../../packages/gateway/src/services/mobile-push.ts';

type Notification = Parameters<MobilePushService['sendChatCompleted']>[1];
type Call = { op: string; cases: Notification[] };
function isRecord(value: unknown): value is Record<string, unknown> {
  return typeof value === 'object' && value !== null && !Array.isArray(value);
}

export async function dispatch(call: Call) {
  if (call.op !== 'nativemobilepush.payloads' || !Array.isArray(call.cases)) {
    throw new Error('unknown mobile push fixture operation');
  }
  const { db, sqlite } = await openDatabase(':memory:');
  const log = console.log;
  console.log = (...values: unknown[]) => console.error(...values);
  try {
    migrateDatabase(sqlite);
    const messages: unknown[] = [];
    const transport = Object.assign(async (url: unknown, init?: RequestInit) => {
      if (url !== 'https://fcm.googleapis.com/v1/projects/fixture/messages:send'
        || typeof init?.body !== 'string') throw new Error('unexpected fixture push request');
      const body: unknown = JSON.parse(init.body);
      if (!isRecord(body) || !isRecord(body.message) || body.message.token !== 'owner-token') {
        throw new Error('fixture push must target only the owner');
      }
      messages.push(body);
      return new Response('{}', { status: 200 });
    }, fetch);
    const service = new MobilePushService(db, {
      project_id: 'fixture', client_email: 'fixture@example.invalid', private_key: 'unused',
    }, transport);
    Object.assign(service, {
      accessToken: { value: 'fixture-token', expiresAt: Date.now() + 3_600_000 },
    });
    service.register('owner-phone', 'owner', 'owner-token');
    service.register('other-phone', 'other', 'other-token');
    const results = [];
    for (const notification of call.cases) {
      messages.length = 0;
      const count = await service.sendChatCompleted('owner', notification);
      if (count !== 1 || messages.length !== 1) throw new Error('unexpected fixture recipient count');
      results.push(messages[0]);
    }
    // Unregistered ephemeral material exercises the native signer; transports are local fixtures only.
    const { privateKey } = generateKeyPairSync('rsa', {
      modulusLength: 2048,
      publicKeyEncoding: { type: 'spki', format: 'pem' },
      privateKeyEncoding: { type: 'pkcs8', format: 'pem' },
    });
    return { privateKey, results };
  } finally {
    console.log = log;
    sqlite.close();
  }
}
