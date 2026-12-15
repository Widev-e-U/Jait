import { migrateDatabase, openDatabase } from '../../../packages/gateway/src/db/connection.ts';
import { refreshChatUsage } from '../../../packages/gateway/src/services/chat-usage-refresh.ts';
import { getChatUsageHistory } from '../../../packages/gateway/src/services/chat-usage-history.ts';

type UsageCall = {
  op: string;
  user: string;
  period: 'month' | 'year';
  now: string;
  rows: [id: string, owner: string, role: string, at: string, flow: string][];
};

export async function dispatch(call: UsageCall) {
  if (call.op !== 'nativechatusage.history') throw new Error('unknown chat usage operation');
  const { db, sqlite } = await openDatabase(':memory:');
  const originalLog = console.log;
  console.log = console.error;
  try {
    migrateDatabase(sqlite);
    const session = sqlite.prepare(`INSERT OR IGNORE INTO sessions (id, user_id, created_at, last_active_at)
      VALUES (?, ?, ?, ?)`);
    const message = sqlite.prepare(`INSERT INTO messages (id, session_id, role, content, created_at, context_flow)
      VALUES (?, ?, ?, '', ?, ?)`);
    for (const [id, owner, role, at, flow] of call.rows) {
      session.run(owner, owner, at, at);
      message.run(id, owner, role, at, flow);
    }
    await refreshChatUsage(sqlite);
    return getChatUsageHistory(db, call.user, call.period, new Date(call.now));
  } finally {
    console.log = originalLog;
    sqlite.close();
  }
}
