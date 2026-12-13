/** Disposable fixture transport. Rust owns assertions and native execution. */
import { mkdirSync, realpathSync, copyFileSync, readFileSync } from 'node:fs';
import { createRequire } from 'node:module';
import { join, resolve } from 'node:path';
import { fileURLToPath } from 'node:url';
import { openDatabase, migrateDatabase, getSchemaVersion } from '../../../packages/gateway/src/db/connection.ts';
import { migrations } from '../../../packages/gateway/src/db/migrations.ts';
import { uuidv7, newActionId } from '../../../packages/gateway/src/db/uuidv7.ts';
import { getStateDirectory } from '../../../packages/gateway/src/state-directory.ts';
import { resolveDatabasePath } from '../../../packages/gateway/src/db/connection.ts';

const root = fileURLToPath(new URL('../../../', import.meta.url));
const base = join(root, '.jait/artifacts/gateway-rust/native-storage');
function directory(id: string): string {
  if (!/^[a-z0-9-]{1,64}$/.test(id)) throw new Error('fixture ID required');
  const path = join(base, id);
  mkdirSync(path, { recursive: true });
  if (realpathSync(path) !== path) throw new Error('fixture symlink rejected');
  return path;
}
type Call = { op: string; id: string; file?: string; versions?: number[]; timestamps?: number[]; entropy?: number[]; settings?: Record<string,string>; explicit?: string; seed?: string; expectedFailure?: boolean };
async function schemaDeclarations() {
  const source = new URL('../../../packages/gateway/src/db/schema.ts', import.meta.url);
  const require = createRequire(source);
  const schema = await import(source.href);
  const { getTableConfig, SQLiteSyncDialect } = require('drizzle-orm/sqlite-core');
  const { getTableColumns } = require('drizzle-orm');
  const dialect = new SQLiteSyncDialect();
  const order = Array.from(readFileSync(source, 'utf8').matchAll(/^export const (\w+) = sqliteTable\(/gm), match => match[1]);
  if (order.length !== Object.keys(schema).length) throw new Error('schema export inventory differs from the declarations');
  const names = new Map(Object.entries(schema).map(([name, table]) => [table, name]));
  const key = (table: unknown, column: unknown) => {
    const entry = Object.entries(getTableColumns(table)).find(([, candidate]) => candidate === column);
    if (!entry) throw new Error('foreign key or index references an unknown column');
    return entry[0];
  };
  return order.map(name => {
    const table = schema[name];
    const config = getTableConfig(table);
    if (config.uniqueConstraints.length || config.checks.length) throw new Error(`unmapped schema constraint in ${name}`);
    const references = config.foreignKeys.map((fk: any) => ({ ...fk.reference(), onDelete: fk.onDelete ?? null }));
    const columns = Object.entries(getTableColumns(table) as Record<string, any>).map(([keyName, column]) => {
      const ref = references.find(({ columns }: any) => columns.length === 1 && columns[0] === column);
      return { key: keyName, name: column.name, kind: column.getSQLType(), booleanMode: column.dataType === 'boolean',
        primaryKey: column.primary, notNull: column.notNull, unique: column.isUnique, default: column.default ?? null,
        reference: ref ? { table: names.get(ref.foreignTable), column: key(ref.foreignTable, ref.foreignColumns[0]), onDelete: ref.onDelete } : null };
    });
    const indexes = config.indexes.map(({ config: index }: any) => {
      const predicate = index.where ? dialect.sqlToQuery(index.where) : null;
      if (predicate?.params.length) throw new Error(`parameterized index predicate in ${name}`);
      return { name: index.name, columns: index.columns.map((column: unknown) => key(table, column)), unique: index.unique,
        predicate: predicate?.sql ?? null };
    });
    const primaryKeys = config.primaryKeys.map(({ columns }: any) => columns.map((column: unknown) => key(table, column)));
    return { var: name, name: config.name, columns, indexes, primaryKeys };
  });
}
async function sqliteTransactionTrace() {
  const { openRawSqlite } = await import('../../../packages/gateway/src/db/sqlite-shim.ts');
  const db = await openRawSqlite(':memory:');
  const refused = (run: () => unknown, expected: RegExp): string => {
    try { run(); } catch (error) {
      if (!(error instanceof Error) || !expected.test(error.message)) throw error;
      return error.message;
    }
    throw new Error('transaction should have failed');
  };
  try {
    db.exec(`PRAGMA foreign_keys = ON;
CREATE TABLE parent (id INTEGER PRIMARY KEY);
INSERT INTO parent VALUES (1);
CREATE TABLE entries (
  id INTEGER PRIMARY KEY,
  parent_id INTEGER REFERENCES parent(id) DEFERRABLE INITIALLY DEFERRED,
  label TEXT,
  payload BLOB
);`);
    const insert = db.prepare('INSERT INTO entries VALUES (?,?,?,?)');
    const commits = (['deferred', 'immediate', 'exclusive'] as const).map((mode, index) => {
      const id = index + 1;
      return db.transaction(() => {
        insert.run(id, 1, id === 2 ? null : `entry ${id} 🌱`, new Uint8Array([0, 255, id]));
        return id;
      })[mode]();
    });
    const body = refused(() => db.transaction(() => {
      insert.run(99, 1, 'body rolled back', null);
      throw new Error('fixture body failed');
    }).deferred(), /^fixture body failed$/);
    refused(() => db.transaction(() => {
      insert.run(100, 2, 'commit rolled back', null);
    }).immediate(), /foreign key/i);
    const entries = db.prepare('SELECT id, label, payload FROM entries ORDER BY id').all() as Array<{id: number; label: string | null; payload: Uint8Array}>;
    const statement = db.prepare('SELECT id AS "10", payload AS "2", label FROM entries');
    const columns = statement.columns;
    return {
      commits, body,
      miss: db.prepare('SELECT label FROM entries WHERE id = ?').get(99) ?? null,
      rows: entries.map(({id, label, payload}) => ({id, label, bytes: Array.from(payload)})),
      columns: (typeof columns === 'function' ? columns.call(statement) : columns)?.map(({name}) => name)
        ?? (statement as typeof statement & {columnNames?: string[]}).columnNames,
    };
  } finally { db.close(); }
}
export async function dispatch(call: Call): Promise<unknown> {
  if (call.op === 'nativestorage.sqliteTransactionTrace') return sqliteTransactionTrace();
  if (call.op === 'nativestorage.schemaDeclarations') return schemaDeclarations();
  if (call.op === 'nativestorage.identifier') {
    const originalNow = Date.now;
    const originalRandom = crypto.getRandomValues;
    if (!call.timestamps || call.entropy?.length !== 16) throw new Error('identifier inputs required');
    crypto.getRandomValues = ((bytes: Uint8Array) => { bytes.set(call.entropy!); return bytes; }) as typeof crypto.getRandomValues;
    try {
      return call.timestamps.map(timestamp => {
        Date.now = () => timestamp;
        return { uuid: uuidv7(), action: newActionId() };
      });
    } finally { Date.now = originalNow; crypto.getRandomValues = originalRandom; }
  }
  const schemaVersion = Math.max(...migrations.map(migration => migration.id));
  if (call.op === 'nativestorage.schemaVersion') return schemaVersion;
  if (call.op === 'nativestorage.paths') {
    const original = process.env.JAIT_STATE_DIR;
    try {
      if (call.settings?.JAIT_STATE_DIR === undefined) delete process.env.JAIT_STATE_DIR;
      else process.env.JAIT_STATE_DIR = call.settings.JAIT_STATE_DIR;
      const state = getStateDirectory();
      return { state, database: resolveDatabasePath(call.explicit, call.settings ?? {}) };
    } catch (error) { return { error: error instanceof Error ? error.message : String(error) }; }
    finally {
      if (original === undefined) delete process.env.JAIT_STATE_DIR;
      else process.env.JAIT_STATE_DIR = original;
    }
  }
  const dir = directory(call.id);
  const log = console.log;
  console.log = (...args) => console.error(...args);
  try {
    if (call.op === 'nativestorage.prefixes') {
      if (!call.versions || call.versions.length > 8 || call.versions.some(n => !Number.isInteger(n) || n < 0 || n > schemaVersion)) throw new Error('schema prefixes required');
      const observations = [];
      for (const version of call.versions) {
        const reference = join(dir, `reference-${version}.db`);
        const native = join(dir, `native-${version}.db`);
        const { sqlite } = await openDatabase(reference);
        try {
          sqlite.exec('CREATE TABLE _migrations (id INTEGER PRIMARY KEY, name TEXT NOT NULL, applied_at TEXT NOT NULL)');
          for (const migration of [...migrations].sort((a,b) => a.id-b.id).filter(m => m.id <= version)) {
            migration.run(sqlite);
            sqlite.prepare('INSERT INTO _migrations VALUES (?,?,?)').run(migration.id,migration.name,'2026-01-01T00:00:00.000Z');
          }
          if (version >= 1) {
            const pathColumn = version < 37 ? 'workspace_path' : 'project_path';
            const insert = sqlite.prepare(`INSERT INTO sessions (id,user_id,name,${pathColumn},created_at,last_active_at) VALUES (?,?,?,?,?,?)`);
            for (const [id,user,name,path] of [
              ['s1','owner','  First  ','/fixture/shared/'], ['s2','owner','Second','/fixture/shared/'],
              ['s3','other','Other','/fixture/shared/'], ['s4',null,'  Lone  ',null],
              ['s5','owner','Windows','C:\\fixture\\資料\\'], ['s6','owner','Root','/']
            ]) insert.run(id,user,name,path,'2026-01-01T00:00:00.000Z','2026-01-02T00:00:00.000Z');
            sqlite.exec(`INSERT INTO messages(id,session_id,role,content,created_at) VALUES ('msg','s1','user','保持 🦀','2026-01-01T00:00:00.000Z')`);
          }
          if (version >= 4 && version < 37) {
            for (const key of ['panel','tabs','layout','layout.mobile']) sqlite.prepare('INSERT INTO session_state VALUES (?,?,?,?)').run('s1',`workspace.${key}`,'{"preserved":true}','2026-01-01');
          }
          if (call.seed) sqlite.exec(call.seed);
          // Snapshot committed WAL contents before copying the main database file.
          sqlite.exec('PRAGMA wal_checkpoint(TRUNCATE)');
        } finally { sqlite.close(); }
        copyFileSync(reference,native);
        const updated = await openDatabase(reference);
        let migrationError: string | undefined;
        try { migrateDatabase(updated.sqlite); }
        catch (error) {
          if (!call.expectedFailure) throw error;
          migrationError = error instanceof Error ? error.message : String(error);
        } finally { updated.sqlite.close(); }
        observations.push({ version, native, reference, migrationError });
      }
      return observations;
    }
    if (call.op === 'nativestorage.reopen') {
      if (!call.file || resolve(call.file) !== call.file || !call.file.startsWith(`${dir}/`) || realpathSync(call.file) !== call.file) throw new Error('owned fixture required');
      const { sqlite } = await openDatabase(call.file);
      try {
        migrateDatabase(sqlite);
        return { version:getSchemaVersion(sqlite), integrity:sqlite.prepare('PRAGMA integrity_check').all(), sessions:sqlite.prepare('SELECT id,name FROM sessions ORDER BY id').all() };
      } finally { sqlite.close(); }
    }
    throw new Error('unknown native storage operation');
  } finally { console.log = log; }
}
