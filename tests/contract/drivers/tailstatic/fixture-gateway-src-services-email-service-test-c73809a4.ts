// Translated fixture from packages/gateway/src/services/email/service.test.ts; expected literals are in tail_static.rs.
import { mkdir, mkdtemp, readFile, rm, symlink, writeFile } from "node:fs/promises";
import { join } from "node:path";
import { fileURLToPath } from "node:url";
import { FileSystemSurface } from "../../../../packages/gateway/src/surfaces/filesystem.js";
import { SurfaceRegistry } from "../../../../packages/gateway/src/surfaces/registry.js";
import { createEmailTools } from "../../../../packages/gateway/src/tools/email-tools.js";
import { createJaitCatalogTool } from "../../../../packages/gateway/src/tools/catalog-tools.js";
import { ToolRegistry } from "../../../../packages/gateway/src/tools/registry.js";
import { GmailClient } from "../../../../packages/gateway/src/services/email/gmail.js";
import { ImapMailboxClient } from "../../../../packages/gateway/src/services/email/imap.js";
import { userSecrets } from "../../../../packages/gateway/src/db/schema.js";
import { migrateDatabase, openDatabase, type JaitDB } from "../../../../packages/gateway/src/db/connection.js";
import type { SqliteDatabase } from "../../../../packages/gateway/src/db/sqlite-shim.js";
import { UserSecretService } from "../../../../packages/gateway/src/services/user-secrets.js";
import { EmailService } from "../../../../packages/gateway/src/services/email/service.js";
import { vi } from '../tailmock.ts';
import { createRequire as __jait_createRequire } from 'node:module';
import { observe as __jait_observe } from '../tailtransport.ts';
import { mkdir as __jait_mkdir } from 'node:fs/promises';
import { fileURLToPath as __jait_fileURLToPath } from 'node:url';
const __jait_original_url=new URL("../../../../packages/gateway/src/services/email/service.test.ts",import.meta.url).href;
const __jait_require=__jait_createRequire(__jait_original_url);
const __jait_original_dir=__jait_fileURLToPath(new URL('.',__jait_original_url));
const __jait_fixture_dir=__jait_fileURLToPath(new URL('../../../../.jait/artifacts/gateway-rust-readiness/tailstatic-fixtures/',import.meta.url));
const __jait_symbols=new Map<symbol,number>();
const __jait_nestedRefs=new WeakMap<object,number>();let __jait_nextNestedRef=1;
function __jait_nestedRef(value:object):number{let id=__jait_nestedRefs.get(value);if(!id){id=__jait_nextNestedRef++;__jait_nestedRefs.set(value,id)}return id;}
// Fixture transport only. Rust owns all comparison semantics.
function __jait_boxed(value: any): any {
 const type=typeof value;
 if(type==='symbol'){let id=__jait_symbols.get(value);if(!id){id=__jait_symbols.size+1;__jait_symbols.set(value,id)}return {type,value:id};}
 if(type==='function')return {type,name:value.name};
 if(type==='undefined')return {type};
 if(type==='bigint')return {type,value:String(value)};
 if(type==='number'&&!Number.isFinite(value))return {type:'nonfinite',value:String(value)};
 const prototype=type==='object'&&value!==null?(Object.getPrototypeOf(value)?.constructor?.name??null):null;
 if(value instanceof Error)value={...value,name:value.name,message:value.message,...('cause' in value?{cause:value.cause}:{})};
 return JSON.parse(JSON.stringify({type,value,prototype},function(this:any,_key:string,child:any){const original=Object.getOwnPropertyDescriptor(this,_key)?.value;if(original instanceof Date)return {__jait_type:'date',value:Number.isNaN(original.getTime())?'NaN':original.toISOString()};if(typeof child==='string'&&!child.isWellFormed())return {__jait_type:'utf16',units:Array.from({length:child.length},(_,i)=>child.charCodeAt(i))};if(typeof AbortSignal!=='undefined'&&child instanceof AbortSignal)return {__jait_type:'AbortSignal',aborted:child.aborted,ref:__jait_nestedRef(child)};if(child instanceof Map)return {__jait_type:'map',entries:[...child]};if(child instanceof Set)return {__jait_type:'set',values:[...child]};if(child instanceof RegExp)return {__jait_type:'regexp',source:child.source,flags:child.flags};if(ArrayBuffer.isView(child)&&!(child instanceof DataView))return {__jait_type:child.constructor.name,values:Array.from(child as any)};if(typeof child==='number'&&!Number.isFinite(child))return {__jait_type:'nonfinite',value:String(child)};return typeof child==='bigint'?{__jait_type:'bigint',value:String(child)}:typeof child==='undefined'?{__jait_type:'undefined'}:typeof child==='function'?{__jait_type:'function',ref:__jait_nestedRef(child)}:child;}));
}

export async function run(name: string): Promise<unknown> {
 await __jait_mkdir(__jait_fixture_dir,{recursive:true});
 const __jait_observations: any[]=[];
 const __jait_record=(row:any)=>{__jait_observations.push(row);__jait_observe(row)};
 const __jait_refs=new WeakMap<object,number>(); let __jait_nextRef=1;
 const __jait_ref=(v:any)=>{if((typeof v!=='object'||v===null)&&typeof v!=='function')return null;let n=__jait_refs.get(v);if(!n){n=__jait_nextRef++;__jait_refs.set(v,n)}return n};
 const __jait_capture=(slot:number,actual:any,...other:any[])=>{const row:any={slot,actual:__jait_boxed(actual),ref:__jait_ref(actual)};if(Array.isArray(actual)||actual instanceof Set)row.itemRefs=Array.from(actual,__jait_ref);if(other.length){row.other=__jait_boxed(other[0]);row.otherRef=__jait_ref(other[0])}__jait_record(row)};
 const __jait_captureType=(slot:number,actual:any)=>__jait_record({slot,actual:(typeof actual==='object'&&actual!==null)?{type:'object',value:{}}:__jait_boxed(actual)});
 const __jait_captureResolved=async(slot:number,p:Promise<unknown>,...other:any[])=>__jait_capture(slot,await p,...other);
 const __jait_errorRow=(slot:number,e:any,expected?:any)=>{const errorTypes=[],prototypes=[];let p=e&&typeof e==='object'?Object.getPrototypeOf(e):null;while(p){if(p.constructor?.name)errorTypes.push(p.constructor.name);prototypes.push(__jait_ref(p));p=Object.getPrototypeOf(p)}const identity=typeof expected==='function';if(identity&&(expected[Symbol.hasInstance]!==Function.prototype[Symbol.hasInstance]||expected.prototype===null||typeof expected.prototype!=='object'))throw new Error('unsupported exception constructor identity');return {slot,threw:true,error:String(e instanceof Error?e.message:e),errorTypes,...(identity?{prototypes,expectedPrototype:__jait_ref(expected.prototype)}:{})}};
 const __jait_thrown=(slot:number,fn:()=>unknown,...other:any[])=>{let row:any;try{fn();row={slot,threw:false}}catch(e){row=__jait_errorRow(slot,e,other[0])}if(other.length)row.other=__jait_boxed(other[0]);__jait_record(row)};
 const __jait_rejected=async(slot:number,p:Promise<unknown>,...other:any[])=>{let row:any;try{await p;row={slot,threw:false}}catch(e){row=__jait_errorRow(slot,e,other[0])}if(other.length)row.other=__jait_boxed(other[0]);__jait_record(row)};
 const __jait_captureRejected=async(slot:number,p:Promise<unknown>,...other:any[])=>{let row:any;try{const actual=await p;row={slot,threw:false,actual:__jait_boxed(actual)}}catch(e){row={...__jait_errorRow(slot,e,other[0]),actual:__jait_boxed(e)}}if(other.length)row.other=__jait_boxed(other[0]);__jait_record(row)};
 const __jait_instance=(slot:number,actual:any,expected:any,threw?:boolean)=>{const prototypes=[];let p=actual==null?null:Object.getPrototypeOf(actual);while(p){prototypes.push(__jait_ref(p));p=Object.getPrototypeOf(p)}__jait_record({slot,prototypes,expectedPrototype:__jait_ref(expected.prototype),...(threw===undefined?{}:{threw})})};
 const __jait_instanceRejected=async(slot:number,p:Promise<unknown>,expected:any)=>{let actual:any,threw=false;try{actual=await p}catch(e){actual=e;threw=true}__jait_instance(slot,actual,expected,threw)};
 switch(name){
case "tailstatic_packages_gateway_src_services_email_service_test_ts_41_3": {


let sqlite: SqliteDatabase;
let db: JaitDB;
let secrets: UserSecretService;
let service: EmailService;
function seedMailbox(owner: string, address: string, provider = "gmail") {
  const internal = service as unknown as {
    upsertAccount(owner: string, provider: string, email: string): { id: string };
    storeTokens(id: string, owner: string, tokens: unknown): void;
  };
  const account = internal.upsertAccount(owner, provider, address);
  internal.storeTokens(account.id, owner, { accessToken: "test-access-token", refreshToken: "refresh-token", expiresAt: Date.now() + 1e6 });
  return account;
}
const __jait_hook_1045 = async () => {
  const opened = await openDatabase(":memory:");
  sqlite = opened.sqlite;
  db = opened.db;
  migrateDatabase(sqlite);
  secrets = new UserSecretService(db, "test-secret");
  service = new EmailService(db, secrets);
  delete process.env["GMAIL_OAUTH_CLIENT_ID"];
  delete process.env["GMAIL_OAUTH_CLIENT_SECRET"];
};
const __jait_hook_1390 = () => {
  vi.restoreAllMocks();
  vi.unstubAllGlobals();
  sqlite.close();
};
/*__jait_scope_open__*/{
await __jait_hook_1045();
try {
await (async()=>{

    const account = (service as unknown as { upsertAccount: (u: string, p: string, e: string) => { id: string } }).upsertAccount("u1", "gmail", "me@gmail.com");
    (service as unknown as { storeTokens: (id: string, u: string, t: unknown) => void }).storeTokens(account.id, "u1", { accessToken: "a", refreshToken: "r", expiresAt: Date.now() + 1e6 });
    const messages = [{ id: "one" }] as Awaited<ReturnType<GmailClient["listMessages"]>>;
    vi.spyOn(GmailClient.prototype, "listMessages").mockResolvedValue(messages);
    vi.spyOn(GmailClient.prototype, "deleteMessage").mockResolvedValue();
    __jait_captureType(0, (service.cachedInbox("u1", account.id)));
    await service.listMessages("u1", account.id, { folder: "inbox", limit: 30 });
    __jait_capture(1, (service.cachedInbox("u1", account.id)), (messages));
    __jait_thrown(2, () => service.cachedInbox("u2", account.id));
    await service.deleteMessage("u1", account.id, "one");
    __jait_captureType(3, (service.cachedInbox("u1", account.id)));
  
})();

} finally {
await __jait_hook_1390();
}
}

break;
}
case "tailstatic_packages_gateway_src_services_email_service_test_ts_55_3": {


let sqlite: SqliteDatabase;
let db: JaitDB;
let secrets: UserSecretService;
let service: EmailService;
function seedMailbox(owner: string, address: string, provider = "gmail") {
  const internal = service as unknown as {
    upsertAccount(owner: string, provider: string, email: string): { id: string };
    storeTokens(id: string, owner: string, tokens: unknown): void;
  };
  const account = internal.upsertAccount(owner, provider, address);
  internal.storeTokens(account.id, owner, { accessToken: "test-access-token", refreshToken: "refresh-token", expiresAt: Date.now() + 1e6 });
  return account;
}
const __jait_hook_1045 = async () => {
  const opened = await openDatabase(":memory:");
  sqlite = opened.sqlite;
  db = opened.db;
  migrateDatabase(sqlite);
  secrets = new UserSecretService(db, "test-secret");
  service = new EmailService(db, secrets);
  delete process.env["GMAIL_OAUTH_CLIENT_ID"];
  delete process.env["GMAIL_OAUTH_CLIENT_SECRET"];
};
const __jait_hook_1390 = () => {
  vi.restoreAllMocks();
  vi.unstubAllGlobals();
  sqlite.close();
};
/*__jait_scope_open__*/{
await __jait_hook_1045();
try {
await (async()=>{

    __jait_capture(0, (service.configuredProviders("u1")));
    service.saveAppCredentials("u1", "gmail", { clientId: "cid", clientSecret: "secret" });
    __jait_capture(1, (service.configuredProviders("u1")));
  
})();

} finally {
await __jait_hook_1390();
}
}

break;
}
case "tailstatic_packages_gateway_src_services_email_service_test_ts_61_3": {


let sqlite: SqliteDatabase;
let db: JaitDB;
let secrets: UserSecretService;
let service: EmailService;
function seedMailbox(owner: string, address: string, provider = "gmail") {
  const internal = service as unknown as {
    upsertAccount(owner: string, provider: string, email: string): { id: string };
    storeTokens(id: string, owner: string, tokens: unknown): void;
  };
  const account = internal.upsertAccount(owner, provider, address);
  internal.storeTokens(account.id, owner, { accessToken: "test-access-token", refreshToken: "refresh-token", expiresAt: Date.now() + 1e6 });
  return account;
}
const __jait_hook_1045 = async () => {
  const opened = await openDatabase(":memory:");
  sqlite = opened.sqlite;
  db = opened.db;
  migrateDatabase(sqlite);
  secrets = new UserSecretService(db, "test-secret");
  service = new EmailService(db, secrets);
  delete process.env["GMAIL_OAUTH_CLIENT_ID"];
  delete process.env["GMAIL_OAUTH_CLIENT_SECRET"];
};
const __jait_hook_1390 = () => {
  vi.restoreAllMocks();
  vi.unstubAllGlobals();
  sqlite.close();
};
/*__jait_scope_open__*/{
await __jait_hook_1045();
try {
await (async()=>{

    process.env["GMAIL_OAUTH_CLIENT_ID"] = "env-id";
    process.env["GMAIL_OAUTH_CLIENT_SECRET"] = "env-secret";
    __jait_capture(0, (service.resolveCredentials("gmail", "u1")));
  
})();

} finally {
await __jait_hook_1390();
}
}

break;
}
case "tailstatic_packages_gateway_src_services_email_service_test_ts_67_3": {


let sqlite: SqliteDatabase;
let db: JaitDB;
let secrets: UserSecretService;
let service: EmailService;
function seedMailbox(owner: string, address: string, provider = "gmail") {
  const internal = service as unknown as {
    upsertAccount(owner: string, provider: string, email: string): { id: string };
    storeTokens(id: string, owner: string, tokens: unknown): void;
  };
  const account = internal.upsertAccount(owner, provider, address);
  internal.storeTokens(account.id, owner, { accessToken: "test-access-token", refreshToken: "refresh-token", expiresAt: Date.now() + 1e6 });
  return account;
}
const __jait_hook_1045 = async () => {
  const opened = await openDatabase(":memory:");
  sqlite = opened.sqlite;
  db = opened.db;
  migrateDatabase(sqlite);
  secrets = new UserSecretService(db, "test-secret");
  service = new EmailService(db, secrets);
  delete process.env["GMAIL_OAUTH_CLIENT_ID"];
  delete process.env["GMAIL_OAUTH_CLIENT_SECRET"];
};
const __jait_hook_1390 = () => {
  vi.restoreAllMocks();
  vi.unstubAllGlobals();
  sqlite.close();
};
/*__jait_scope_open__*/{
await __jait_hook_1045();
try {
await (async()=>{

    __jait_thrown(0, () => service.startConnect({ userId: "u1", provider: "gmail", redirectUri: "http://x/cb" }));
  
})();

} finally {
await __jait_hook_1390();
}
}

break;
}
case "tailstatic_packages_gateway_src_services_email_service_test_ts_72_3": {


let sqlite: SqliteDatabase;
let db: JaitDB;
let secrets: UserSecretService;
let service: EmailService;
function seedMailbox(owner: string, address: string, provider = "gmail") {
  const internal = service as unknown as {
    upsertAccount(owner: string, provider: string, email: string): { id: string };
    storeTokens(id: string, owner: string, tokens: unknown): void;
  };
  const account = internal.upsertAccount(owner, provider, address);
  internal.storeTokens(account.id, owner, { accessToken: "test-access-token", refreshToken: "refresh-token", expiresAt: Date.now() + 1e6 });
  return account;
}
const __jait_hook_1045 = async () => {
  const opened = await openDatabase(":memory:");
  sqlite = opened.sqlite;
  db = opened.db;
  migrateDatabase(sqlite);
  secrets = new UserSecretService(db, "test-secret");
  service = new EmailService(db, secrets);
  delete process.env["GMAIL_OAUTH_CLIENT_ID"];
  delete process.env["GMAIL_OAUTH_CLIENT_SECRET"];
};
const __jait_hook_1390 = () => {
  vi.restoreAllMocks();
  vi.unstubAllGlobals();
  sqlite.close();
};
/*__jait_scope_open__*/{
await __jait_hook_1045();
try {
await (async()=>{

    service.saveAppCredentials("u1", "gmail", { clientId: "cid", clientSecret: "secret" });
    const { authUrl } = service.startConnect({ userId: "u1", provider: "gmail", redirectUri: "http://x/cb" });
    const url = new URL(authUrl);
    __jait_capture(0, (url.origin + url.pathname));
    __jait_capture(1, (url.searchParams.get("client_id")));
    __jait_capture(2, (url.searchParams.get("code_challenge_method")));
    __jait_capture(3, (url.searchParams.get("redirect_uri")));
    __jait_captureType(4, (url.searchParams.get("state")));
  
})();

} finally {
await __jait_hook_1390();
}
}

break;
}
case "tailstatic_packages_gateway_src_services_email_service_test_ts_83_3": {


let sqlite: SqliteDatabase;
let db: JaitDB;
let secrets: UserSecretService;
let service: EmailService;
function seedMailbox(owner: string, address: string, provider = "gmail") {
  const internal = service as unknown as {
    upsertAccount(owner: string, provider: string, email: string): { id: string };
    storeTokens(id: string, owner: string, tokens: unknown): void;
  };
  const account = internal.upsertAccount(owner, provider, address);
  internal.storeTokens(account.id, owner, { accessToken: "test-access-token", refreshToken: "refresh-token", expiresAt: Date.now() + 1e6 });
  return account;
}
const __jait_hook_1045 = async () => {
  const opened = await openDatabase(":memory:");
  sqlite = opened.sqlite;
  db = opened.db;
  migrateDatabase(sqlite);
  secrets = new UserSecretService(db, "test-secret");
  service = new EmailService(db, secrets);
  delete process.env["GMAIL_OAUTH_CLIENT_ID"];
  delete process.env["GMAIL_OAUTH_CLIENT_SECRET"];
};
const __jait_hook_1390 = () => {
  vi.restoreAllMocks();
  vi.unstubAllGlobals();
  sqlite.close();
};
/*__jait_scope_open__*/{
await __jait_hook_1045();
try {
await (async()=>{

    await __jait_rejected(0, service.completeConnect({ code: "c", state: "nope" }));
  
})();

} finally {
await __jait_hook_1390();
}
}

break;
}
case "tailstatic_packages_gateway_src_services_email_service_test_ts_87_3": {


let sqlite: SqliteDatabase;
let db: JaitDB;
let secrets: UserSecretService;
let service: EmailService;
function seedMailbox(owner: string, address: string, provider = "gmail") {
  const internal = service as unknown as {
    upsertAccount(owner: string, provider: string, email: string): { id: string };
    storeTokens(id: string, owner: string, tokens: unknown): void;
  };
  const account = internal.upsertAccount(owner, provider, address);
  internal.storeTokens(account.id, owner, { accessToken: "test-access-token", refreshToken: "refresh-token", expiresAt: Date.now() + 1e6 });
  return account;
}
const __jait_hook_1045 = async () => {
  const opened = await openDatabase(":memory:");
  sqlite = opened.sqlite;
  db = opened.db;
  migrateDatabase(sqlite);
  secrets = new UserSecretService(db, "test-secret");
  service = new EmailService(db, secrets);
  delete process.env["GMAIL_OAUTH_CLIENT_ID"];
  delete process.env["GMAIL_OAUTH_CLIENT_SECRET"];
};
const __jait_hook_1390 = () => {
  vi.restoreAllMocks();
  vi.unstubAllGlobals();
  sqlite.close();
};
/*__jait_scope_open__*/{
await __jait_hook_1045();
try {
await (async()=>{

    // Seed an account row + token secret the way completeConnect would.
    const account = (service as unknown as {
      upsertAccount: (u: string, p: string, e: string) => { id: string };
    }).upsertAccount("u1", "gmail", "me@gmail.com");
    (service as unknown as {
      storeTokens: (id: string, u: string, t: unknown) => void;
    }).storeTokens(account.id, "u1", { accessToken: "a", refreshToken: "r", expiresAt: Date.now() + 1e6 });

    __jait_capture(0, (service.listAccounts("u1")));
    __jait_capture(1, (secrets.list("u1", "email-account")));

    __jait_capture(2, (service.disconnect("u1", account.id)));
    __jait_capture(3, (service.listAccounts("u1")));
    __jait_capture(4, (secrets.list("u1", "email-account")));
  
})();

} finally {
await __jait_hook_1390();
}
}

break;
}
case "tailstatic_packages_gateway_src_services_email_service_test_ts_104_3": {


let sqlite: SqliteDatabase;
let db: JaitDB;
let secrets: UserSecretService;
let service: EmailService;
function seedMailbox(owner: string, address: string, provider = "gmail") {
  const internal = service as unknown as {
    upsertAccount(owner: string, provider: string, email: string): { id: string };
    storeTokens(id: string, owner: string, tokens: unknown): void;
  };
  const account = internal.upsertAccount(owner, provider, address);
  internal.storeTokens(account.id, owner, { accessToken: "test-access-token", refreshToken: "refresh-token", expiresAt: Date.now() + 1e6 });
  return account;
}
const __jait_hook_1045 = async () => {
  const opened = await openDatabase(":memory:");
  sqlite = opened.sqlite;
  db = opened.db;
  migrateDatabase(sqlite);
  secrets = new UserSecretService(db, "test-secret");
  service = new EmailService(db, secrets);
  delete process.env["GMAIL_OAUTH_CLIENT_ID"];
  delete process.env["GMAIL_OAUTH_CLIENT_SECRET"];
};
const __jait_hook_1390 = () => {
  vi.restoreAllMocks();
  vi.unstubAllGlobals();
  sqlite.close();
};
/*__jait_scope_open__*/{
await __jait_hook_1045();
try {
await (async()=>{

    (service as unknown as { upsertAccount: (u: string, p: string, e: string) => unknown }).upsertAccount("u1", "gmail", "a@gmail.com");
    (service as unknown as { upsertAccount: (u: string, p: string, e: string) => unknown }).upsertAccount("u2", "gmail", "b@gmail.com");
    __jait_capture(0, (service.listAccounts("u1").map((a) => a.email)));
    __jait_capture(1, (service.listAccounts("u2").map((a) => a.email)));
  
})();

} finally {
await __jait_hook_1390();
}
}

break;
}
case "tailstatic_packages_gateway_src_services_email_service_test_ts_122_3": {


let sqlite: SqliteDatabase;
let db: JaitDB;
let secrets: UserSecretService;
let service: EmailService;
function seedMailbox(owner: string, address: string, provider = "gmail") {
  const internal = service as unknown as {
    upsertAccount(owner: string, provider: string, email: string): { id: string };
    storeTokens(id: string, owner: string, tokens: unknown): void;
  };
  const account = internal.upsertAccount(owner, provider, address);
  internal.storeTokens(account.id, owner, { accessToken: "test-access-token", refreshToken: "refresh-token", expiresAt: Date.now() + 1e6 });
  return account;
}
const __jait_hook_1045 = async () => {
  const opened = await openDatabase(":memory:");
  sqlite = opened.sqlite;
  db = opened.db;
  migrateDatabase(sqlite);
  secrets = new UserSecretService(db, "test-secret");
  service = new EmailService(db, secrets);
  delete process.env["GMAIL_OAUTH_CLIENT_ID"];
  delete process.env["GMAIL_OAUTH_CLIENT_SECRET"];
};
const __jait_hook_1390 = () => {
  vi.restoreAllMocks();
  vi.unstubAllGlobals();
  sqlite.close();
};
/*__jait_scope_open__*/{
await __jait_hook_1045();
try {
await (async()=>{

    const personal = seedMailbox("u1", "personal@gmail.com");
    const work = seedMailbox("u1", "work@gmail.com");
    __jait_capture(0, (service.listAccounts("u1")));
    __jait_capture(1, (service.resolveAccount("u1", personal.id).email));
    __jait_capture(2, (service.resolveAccount("u1", work.id).email));
    __jait_thrown(3, () => service.resolveAccount("u1"));
    __jait_thrown(4, () => service.resolveAccount("u2", personal.id));
  
})();

} finally {
await __jait_hook_1390();
}
}

break;
}
case "tailstatic_packages_gateway_src_services_email_service_test_ts_131_3": {


let sqlite: SqliteDatabase;
let db: JaitDB;
let secrets: UserSecretService;
let service: EmailService;
function seedMailbox(owner: string, address: string, provider = "gmail") {
  const internal = service as unknown as {
    upsertAccount(owner: string, provider: string, email: string): { id: string };
    storeTokens(id: string, owner: string, tokens: unknown): void;
  };
  const account = internal.upsertAccount(owner, provider, address);
  internal.storeTokens(account.id, owner, { accessToken: "test-access-token", refreshToken: "refresh-token", expiresAt: Date.now() + 1e6 });
  return account;
}
const __jait_hook_1045 = async () => {
  const opened = await openDatabase(":memory:");
  sqlite = opened.sqlite;
  db = opened.db;
  migrateDatabase(sqlite);
  secrets = new UserSecretService(db, "test-secret");
  service = new EmailService(db, secrets);
  delete process.env["GMAIL_OAUTH_CLIENT_ID"];
  delete process.env["GMAIL_OAUTH_CLIENT_SECRET"];
};
const __jait_hook_1390 = () => {
  vi.restoreAllMocks();
  vi.unstubAllGlobals();
  sqlite.close();
};
/*__jait_scope_open__*/{
await __jait_hook_1045();
try {
await (async()=>{

    const first = seedMailbox("u1", "first@gmail.com");
    const second = seedMailbox("u1", "second@gmail.com");
    service.updateAccount("u1", first.id, { signature: "Alice\nPersonal" });
    service.updateAccount("u1", second.id, { signature: "Alice\nWork" });
    const send = vi.spyOn(GmailClient.prototype, "sendMessage").mockResolvedValue({ id: "sent" });
    await service.sendMessage("u1", first.id, { to: "to@example.com", subject: "Hi", body: "Hello" });
    __jait_capture(0, (send.mock.calls[0][1].body));
    await service.sendMessage("u1", second.id, { to: "to@example.com", subject: "Re: Hi", body: "Reply", replyToMessageId: "original" });
    __jait_capture(1, (send.mock.calls[1][1]));
  
})();

} finally {
await __jait_hook_1390();
}
}

break;
}
case "tailstatic_packages_gateway_src_services_email_service_test_ts_142_3": {


let sqlite: SqliteDatabase;
let db: JaitDB;
let secrets: UserSecretService;
let service: EmailService;
function seedMailbox(owner: string, address: string, provider = "gmail") {
  const internal = service as unknown as {
    upsertAccount(owner: string, provider: string, email: string): { id: string };
    storeTokens(id: string, owner: string, tokens: unknown): void;
  };
  const account = internal.upsertAccount(owner, provider, address);
  internal.storeTokens(account.id, owner, { accessToken: "test-access-token", refreshToken: "refresh-token", expiresAt: Date.now() + 1e6 });
  return account;
}
const __jait_hook_1045 = async () => {
  const opened = await openDatabase(":memory:");
  sqlite = opened.sqlite;
  db = opened.db;
  migrateDatabase(sqlite);
  secrets = new UserSecretService(db, "test-secret");
  service = new EmailService(db, secrets);
  delete process.env["GMAIL_OAUTH_CLIENT_ID"];
  delete process.env["GMAIL_OAUTH_CLIENT_SECRET"];
};
const __jait_hook_1390 = () => {
  vi.restoreAllMocks();
  vi.unstubAllGlobals();
  sqlite.close();
};
/*__jait_scope_open__*/{
await __jait_hook_1045();
try {
await (async()=>{

    const account = seedMailbox("u1", "me@gmail.com");
    service.updateAccount("u1", account.id, { signature: '<img src=x onerror="bad()"> & team' });
    const send = vi.spyOn(GmailClient.prototype, "sendMessage").mockResolvedValue({ id: "sent" });
    await service.sendMessage("u1", account.id, { to: "to@example.com", subject: "Hi", body: "<p>Hi</p>", html: true });
    __jait_capture(0, (send.mock.calls[0][1].body));
    await service.sendMessage("u1", account.id, { to: "to@example.com", subject: "Hi", body: "Hello", includeSignature: false });
    __jait_capture(1, (send.mock.calls[1][1].body));
    service.updateAccount("u1", account.id, { signatureEnabled: false });
    await service.sendMessage("u1", account.id, { to: "to@example.com", subject: "Hi", body: "Hello" });
    __jait_capture(2, (send.mock.calls[2][1].body));
  
})();

} finally {
await __jait_hook_1390();
}
}

break;
}
case "tailstatic_packages_gateway_src_services_email_service_test_ts_154_3": {


let sqlite: SqliteDatabase;
let db: JaitDB;
let secrets: UserSecretService;
let service: EmailService;
function seedMailbox(owner: string, address: string, provider = "gmail") {
  const internal = service as unknown as {
    upsertAccount(owner: string, provider: string, email: string): { id: string };
    storeTokens(id: string, owner: string, tokens: unknown): void;
  };
  const account = internal.upsertAccount(owner, provider, address);
  internal.storeTokens(account.id, owner, { accessToken: "test-access-token", refreshToken: "refresh-token", expiresAt: Date.now() + 1e6 });
  return account;
}
const __jait_hook_1045 = async () => {
  const opened = await openDatabase(":memory:");
  sqlite = opened.sqlite;
  db = opened.db;
  migrateDatabase(sqlite);
  secrets = new UserSecretService(db, "test-secret");
  service = new EmailService(db, secrets);
  delete process.env["GMAIL_OAUTH_CLIENT_ID"];
  delete process.env["GMAIL_OAUTH_CLIENT_SECRET"];
};
const __jait_hook_1390 = () => {
  vi.restoreAllMocks();
  vi.unstubAllGlobals();
  sqlite.close();
};
/*__jait_scope_open__*/{
await __jait_hook_1045();
try {
await (async()=>{

    const account = seedMailbox("u1", "me@gmail.com");
    __jait_thrown(0, () => service.updateAccount("u2", account.id, { signature: "Intruder" }));
    service.updateAccount("u1", account.id, { signature: "Private signature" });
    __jait_capture(1, (service.getAccount("u1", account.id)?.signature));
    __jait_capture(2, (JSON.stringify(db.select().from(userSecrets).all())));
    service.disconnect("u1", account.id);
    __jait_capture(3, (secrets.list("u1", "email-account-settings")));
  
})();

} finally {
await __jait_hook_1390();
}
}

break;
}
case "tailstatic_packages_gateway_src_services_email_service_test_ts_163_3": {


let sqlite: SqliteDatabase;
let db: JaitDB;
let secrets: UserSecretService;
let service: EmailService;
function seedMailbox(owner: string, address: string, provider = "gmail") {
  const internal = service as unknown as {
    upsertAccount(owner: string, provider: string, email: string): { id: string };
    storeTokens(id: string, owner: string, tokens: unknown): void;
  };
  const account = internal.upsertAccount(owner, provider, address);
  internal.storeTokens(account.id, owner, { accessToken: "test-access-token", refreshToken: "refresh-token", expiresAt: Date.now() + 1e6 });
  return account;
}
const __jait_hook_1045 = async () => {
  const opened = await openDatabase(":memory:");
  sqlite = opened.sqlite;
  db = opened.db;
  migrateDatabase(sqlite);
  secrets = new UserSecretService(db, "test-secret");
  service = new EmailService(db, secrets);
  delete process.env["GMAIL_OAUTH_CLIENT_ID"];
  delete process.env["GMAIL_OAUTH_CLIENT_SECRET"];
};
const __jait_hook_1390 = () => {
  vi.restoreAllMocks();
  vi.unstubAllGlobals();
  sqlite.close();
};
/*__jait_scope_open__*/{
await __jait_hook_1045();
try {
await (async()=>{

    const verify = vi.spyOn(ImapMailboxClient.prototype, "verify").mockResolvedValue();
    const config = { email: "me@example.com", imap: { host: "imap.example.com", port: 993, secure: true, user: "me", password: "private-mail-password" }, smtp: { host: "smtp.example.com", port: 465, secure: true, user: "me", password: "private-smtp-password" } };
    const account = await service.connectMailbox("u1", config);
    __jait_capture(0, (verify.mock.calls));
    __jait_capture(1, (account.provider));
    __jait_capture(2, (JSON.stringify(service.listAccounts("u1"))));
    __jait_capture(3, (JSON.stringify(db.select().from(userSecrets).all())));
    const stored = secrets.getValue("u1", "email-account", account.id);
    verify.mockRejectedValue(new Error("authentication failed"));
    await __jait_rejected(4, service.connectMailbox("u1", { ...config, imap: { ...config.imap, password: "wrong" } }));
    __jait_capture(5, (secrets.getValue("u1", "email-account", account.id)), (stored));
  
})();

} finally {
await __jait_hook_1390();
}
}

break;
}
case "tailstatic_packages_gateway_src_services_email_service_test_ts_178_1": {


let sqlite: SqliteDatabase;
let db: JaitDB;
let secrets: UserSecretService;
let service: EmailService;
function seedMailbox(owner: string, address: string, provider = "gmail") {
  const internal = service as unknown as {
    upsertAccount(owner: string, provider: string, email: string): { id: string };
    storeTokens(id: string, owner: string, tokens: unknown): void;
  };
  const account = internal.upsertAccount(owner, provider, address);
  internal.storeTokens(account.id, owner, { accessToken: "test-access-token", refreshToken: "refresh-token", expiresAt: Date.now() + 1e6 });
  return account;
}
const __jait_hook_1045 = async () => {
  const opened = await openDatabase(":memory:");
  sqlite = opened.sqlite;
  db = opened.db;
  migrateDatabase(sqlite);
  secrets = new UserSecretService(db, "test-secret");
  service = new EmailService(db, secrets);
  delete process.env["GMAIL_OAUTH_CLIENT_ID"];
  delete process.env["GMAIL_OAUTH_CLIENT_SECRET"];
};
const __jait_hook_1390 = () => {
  vi.restoreAllMocks();
  vi.unstubAllGlobals();
  sqlite.close();
};
await __jait_hook_1045();
try {
await (async()=>{

  const account = seedMailbox("u1", "me@gmail.com");
  const send = vi.spyOn(GmailClient.prototype, "sendMessage").mockResolvedValue({ id: "sent" });
  await __jait_rejected(0, service.sendMessage("u1", account.id, { to: "person@example.com", subject: "Hello\r\nBcc: victim@example.com", body: "Text" }));
  await __jait_rejected(1, service.sendMessage("u1", account.id, { to: "person@example.com", subject: "Hello", body: "Text", html: "true" as unknown as boolean }));
  __jait_capture(2, (send.mock.calls));

})();

} finally {
await __jait_hook_1390();
}


break;
}
case "tailstatic_packages_gateway_src_services_email_service_test_ts_186_1": {


let sqlite: SqliteDatabase;
let db: JaitDB;
let secrets: UserSecretService;
let service: EmailService;
function seedMailbox(owner: string, address: string, provider = "gmail") {
  const internal = service as unknown as {
    upsertAccount(owner: string, provider: string, email: string): { id: string };
    storeTokens(id: string, owner: string, tokens: unknown): void;
  };
  const account = internal.upsertAccount(owner, provider, address);
  internal.storeTokens(account.id, owner, { accessToken: "test-access-token", refreshToken: "refresh-token", expiresAt: Date.now() + 1e6 });
  return account;
}
const __jait_hook_1045 = async () => {
  const opened = await openDatabase(":memory:");
  sqlite = opened.sqlite;
  db = opened.db;
  migrateDatabase(sqlite);
  secrets = new UserSecretService(db, "test-secret");
  service = new EmailService(db, secrets);
  delete process.env["GMAIL_OAUTH_CLIENT_ID"];
  delete process.env["GMAIL_OAUTH_CLIENT_SECRET"];
};
const __jait_hook_1390 = () => {
  vi.restoreAllMocks();
  vi.unstubAllGlobals();
  sqlite.close();
};
await __jait_hook_1045();
try {
await (async()=>{

  vi.useFakeTimers({ toFake: ["Date"] });
  const started = new Date("2026-10-20T12:00:00.000Z");
  const fetchMock = vi.fn(async () => Response.json({ error: "synthetic_expired_fixture" }, { status: 400 }));
  vi.stubGlobal("fetch", fetchMock);
  try {
    vi.setSystemTime(started);
    service.saveAppCredentials("u1", "gmail", { clientId: "synthetic-client", clientSecret: "synthetic-secret" });
    const { authUrl } = service.startConnect({ userId: "u1", provider: "gmail", redirectUri: "http://fixture.invalid/callback" });
    const state = new URL(authUrl).searchParams.get("state")!;
    vi.setSystemTime(new Date(started.getTime() + 10 * 60_000 + 1));
    await __jait_rejected(0, service.completeConnect({ code: "synthetic-code", state }));
    vi.setSystemTime(started);
    await __jait_rejected(1, service.completeConnect({ code: "synthetic-code", state }));
    __jait_capture(2, (fetchMock.mock.calls));
  } finally {
    vi.unstubAllGlobals();
    vi.useRealTimers();
  }

})();

} finally {
await __jait_hook_1390();
}


break;
}
case "tailstatic_packages_gateway_src_services_email_service_test_ts_207_1": {


let sqlite: SqliteDatabase;
let db: JaitDB;
let secrets: UserSecretService;
let service: EmailService;
function seedMailbox(owner: string, address: string, provider = "gmail") {
  const internal = service as unknown as {
    upsertAccount(owner: string, provider: string, email: string): { id: string };
    storeTokens(id: string, owner: string, tokens: unknown): void;
  };
  const account = internal.upsertAccount(owner, provider, address);
  internal.storeTokens(account.id, owner, { accessToken: "test-access-token", refreshToken: "refresh-token", expiresAt: Date.now() + 1e6 });
  return account;
}
const __jait_hook_1045 = async () => {
  const opened = await openDatabase(":memory:");
  sqlite = opened.sqlite;
  db = opened.db;
  migrateDatabase(sqlite);
  secrets = new UserSecretService(db, "test-secret");
  service = new EmailService(db, secrets);
  delete process.env["GMAIL_OAUTH_CLIENT_ID"];
  delete process.env["GMAIL_OAUTH_CLIENT_SECRET"];
};
const __jait_hook_1390 = () => {
  vi.restoreAllMocks();
  vi.unstubAllGlobals();
  sqlite.close();
};
await __jait_hook_1045();
try {
await (async()=>{

  vi.useFakeTimers({ toFake: ["Date"] });
  const started = new Date("2026-10-20T12:00:00.000Z");
  const fetchMock = vi.fn(async () => Response.json({ error: "synthetic_boundary_fixture" }, { status: 400 }));
  vi.stubGlobal("fetch", fetchMock);
  try {
    vi.setSystemTime(started);
    service.saveAppCredentials("u1", "gmail", { clientId: "synthetic-client", clientSecret: "synthetic-secret" });
    const { authUrl } = service.startConnect({ userId: "u1", provider: "gmail", redirectUri: "http://fixture.invalid/callback" });
    const state = new URL(authUrl).searchParams.get("state")!;
    vi.setSystemTime(new Date(started.getTime() + 10 * 60_000));
    await __jait_rejected(0, service.completeConnect({ code: "synthetic-code", state }));
    await __jait_rejected(1, service.completeConnect({ code: "synthetic-code", state }));
    __jait_capture(2, (fetchMock.mock.calls));
  } finally {
    vi.unstubAllGlobals();
    vi.useRealTimers();
  }

})();

} finally {
await __jait_hook_1390();
}


break;
}
case "tailstatic_packages_gateway_src_services_email_service_test_ts_231_3": {


let sqlite: SqliteDatabase;
let db: JaitDB;
let secrets: UserSecretService;
let service: EmailService;
function seedMailbox(owner: string, address: string, provider = "gmail") {
  const internal = service as unknown as {
    upsertAccount(owner: string, provider: string, email: string): { id: string };
    storeTokens(id: string, owner: string, tokens: unknown): void;
  };
  const account = internal.upsertAccount(owner, provider, address);
  internal.storeTokens(account.id, owner, { accessToken: "test-access-token", refreshToken: "refresh-token", expiresAt: Date.now() + 1e6 });
  return account;
}
const __jait_hook_1045 = async () => {
  const opened = await openDatabase(":memory:");
  sqlite = opened.sqlite;
  db = opened.db;
  migrateDatabase(sqlite);
  secrets = new UserSecretService(db, "test-secret");
  service = new EmailService(db, secrets);
  delete process.env["GMAIL_OAUTH_CLIENT_ID"];
  delete process.env["GMAIL_OAUTH_CLIENT_SECRET"];
};
const __jait_hook_1390 = () => {
  vi.restoreAllMocks();
  vi.unstubAllGlobals();
  sqlite.close();
};
/*__jait_scope_open__*/{
const context = { sessionId: "draft-tests", actionId: "draft-action", projectRoot: "/project", requestedBy: "mcp-client", userId: "u1" };
await __jait_hook_1045();
try {
await (async()=>{

    const account = seedMailbox("u1", "owner@example.test", "outlook");
    service.updateAccount("u1", account.id, { signature: "Jakob\nStandortentwicklung" });
    const registry = new ToolRegistry();
    for (const tool of createEmailTools(service)) registry.register(tool);
    __jait_capture(0, (registry.listForMcp().map(tool => tool.name)));
    const catalog = await createJaitCatalogTool(registry).execute({ pageId: "email" }, context);
    __jait_capture(1, (catalog.data));

    const drafts: { id: string; subject: string; isDraft: boolean }[] = [];
    const graph = vi.fn(async (url: string, init?: RequestInit) => {
      if (url === "https://graph.microsoft.com/v1.0/me/messages" && init?.method === "POST") {
        __jait_capture(2, (init.headers));
        const message = JSON.parse(String(init.body));
        __jait_capture(3, (message));
        const draft = { id: "outlook-draft-1", subject: message.subject, isDraft: true };
        drafts.push(draft);
        return Response.json(draft, { status: 201 });
      }
      if (url.startsWith("https://graph.microsoft.com/v1.0/me/mailFolders/drafts/messages?")) {
        return Response.json({ value: drafts });
      }
      throw new Error(`Unexpected Graph request: ${url}`);
    });
    vi.stubGlobal("fetch", graph);

    const saved = await registry.execute("email_draft", {
      accountId: account.id, subject: "Ladepartnerschaft in Neufeld", body: "Guten Tag,\n\nGerne würden wir den Standort gemeinsam prüfen.",
    }, context);
    __jait_capture(4, (saved), ({ ok: true, data: { accountId: account.id, folder: "drafts", messageId: "outlook-draft-1" } }));
    __jait_capture(5, (await registry.execute("email_list", { accountId: account.id, folder: "drafts" }, context)));
    __jait_capture(6, (graph.mock.calls));
  
})();

} finally {
await __jait_hook_1390();
}
}

break;
}
case "tailstatic_packages_gateway_src_services_email_service_test_ts_269_3": {


let sqlite: SqliteDatabase;
let db: JaitDB;
let secrets: UserSecretService;
let service: EmailService;
function seedMailbox(owner: string, address: string, provider = "gmail") {
  const internal = service as unknown as {
    upsertAccount(owner: string, provider: string, email: string): { id: string };
    storeTokens(id: string, owner: string, tokens: unknown): void;
  };
  const account = internal.upsertAccount(owner, provider, address);
  internal.storeTokens(account.id, owner, { accessToken: "test-access-token", refreshToken: "refresh-token", expiresAt: Date.now() + 1e6 });
  return account;
}
const __jait_hook_1045 = async () => {
  const opened = await openDatabase(":memory:");
  sqlite = opened.sqlite;
  db = opened.db;
  migrateDatabase(sqlite);
  secrets = new UserSecretService(db, "test-secret");
  service = new EmailService(db, secrets);
  delete process.env["GMAIL_OAUTH_CLIENT_ID"];
  delete process.env["GMAIL_OAUTH_CLIENT_SECRET"];
};
const __jait_hook_1390 = () => {
  vi.restoreAllMocks();
  vi.unstubAllGlobals();
  sqlite.close();
};
/*__jait_scope_open__*/{
const context = { sessionId: "draft-tests", actionId: "draft-action", projectRoot: "/project", requestedBy: "mcp-client", userId: "u1" };
await __jait_hook_1045();
try {
await (async()=>{

    const account = seedMailbox("u2", "owner@example.test", "outlook");
    const fetch = vi.fn();
    vi.stubGlobal("fetch", fetch);
    const draft = createEmailTools(service).find(tool => tool.name === "email_draft")!;
    __jait_capture(0, (await draft.execute({ subject: "Ladepartnerschaft\r\nBcc: extra@example.test", body: "Guten Tag,\n\nZum Standortangebot." }, context)));
    __jait_capture(1, (await draft.execute({ accountId: account.id, body: "Guten Tag,\n\nZum Standortangebot." }, context)));
    __jait_capture(2, (fetch.mock.calls));
  
})();

} finally {
await __jait_hook_1390();
}
}

break;
}
case "tailstatic_packages_gateway_src_services_email_service_test_ts_316_3": {


let sqlite: SqliteDatabase;
let db: JaitDB;
let secrets: UserSecretService;
let service: EmailService;
function seedMailbox(owner: string, address: string, provider = "gmail") {
  const internal = service as unknown as {
    upsertAccount(owner: string, provider: string, email: string): { id: string };
    storeTokens(id: string, owner: string, tokens: unknown): void;
  };
  const account = internal.upsertAccount(owner, provider, address);
  internal.storeTokens(account.id, owner, { accessToken: "test-access-token", refreshToken: "refresh-token", expiresAt: Date.now() + 1e6 });
  return account;
}
const __jait_hook_1045 = async () => {
  const opened = await openDatabase(":memory:");
  sqlite = opened.sqlite;
  db = opened.db;
  migrateDatabase(sqlite);
  secrets = new UserSecretService(db, "test-secret");
  service = new EmailService(db, secrets);
  delete process.env["GMAIL_OAUTH_CLIENT_ID"];
  delete process.env["GMAIL_OAUTH_CLIENT_SECRET"];
};
const __jait_hook_1390 = () => {
  vi.restoreAllMocks();
  vi.unstubAllGlobals();
  sqlite.close();
};
/*__jait_scope_open__*/{
const context = { sessionId: "outlook-tests", actionId: "mail-action", projectRoot: "/project", requestedBy: "mcp-client", userId: "u1" };
const base = "https://graph.microsoft.com/v1.0";
let registry: ToolRegistry;
let accountId: string;
function run(name: string, args: Record<string, unknown> = {}) {
    return registry.execute(name, { accountId, ...args }, context);
  }
function mockGraph(responses: Array<[method: string, path: string, body: unknown, response: Response]>) {
    const graph = vi.fn(async (url: string, init?: RequestInit) => {
      const expected = responses.shift();
      if (!expected) throw new Error(`Unexpected Graph request: ${url}`);
      const [method, path, body, response] = expected;
      __jait_capture(0, (url), (base + path));
      __jait_capture(1, (init?.method ?? "GET"), (method));
      __jait_capture(2, (init?.redirect));
      __jait_capture(3, (init?.headers));
      __jait_capture(4, (init?.body === undefined ? undefined : JSON.parse(String(init.body))), (body));
      return response;
    });
    vi.stubGlobal("fetch", graph);
    return graph;
  }
const __jait_hook_17248 = () => {
    accountId = seedMailbox("u1", "owner@outlook.com", "outlook").id;
    registry = new ToolRegistry();
    for (const tool of createEmailTools(service)) registry.register(tool);
  };
await __jait_hook_1045();
await __jait_hook_17248();
try {
await (async()=>{

    const graph = mockGraph([
      ["POST", "/me/messages/source%2Fid/createReplyAll", { comment: "Hello,\n\nThank you." },
        Response.json({ id: "draft", isDraft: true, conversationId: "thread" }, { status: 201 })],
      ["GET", "/me/messages/draft?$select=isDraft", undefined, Response.json({ isDraft: true })],
      ["PATCH", "/me/messages/draft", { subject: "Re: Site plan", ccRecipients: [] }, Response.json({ id: "draft", conversationId: "thread" })],
      ["POST", "/me/messages/draft/send", undefined, new Response(null, { status: 202 })],
    ]);
    __jait_capture(5, (await run("email_conversation_draft", { id: "source/id", action: "replyAll", comment: "Hello,\n\nThank you." })), ({
      ok: true, data: { messageId: "draft", threadId: "thread", accountId },
    }));
    __jait_capture(6, (await run("email_draft_update", { id: "draft", patch: { subject: "Re: Site plan", cc: "" } })));
    __jait_capture(7, (registry.get("email_draft_send")?.defaultConsentLevel));
    __jait_capture(8, (await run("email_draft_send", { id: "draft" })));
    __jait_capture(9, (graph.mock.calls));
  
})();

} finally {
await __jait_hook_1390();
}
}

break;
}
case "tailstatic_packages_gateway_src_services_email_service_test_ts_335_3": {


let sqlite: SqliteDatabase;
let db: JaitDB;
let secrets: UserSecretService;
let service: EmailService;
function seedMailbox(owner: string, address: string, provider = "gmail") {
  const internal = service as unknown as {
    upsertAccount(owner: string, provider: string, email: string): { id: string };
    storeTokens(id: string, owner: string, tokens: unknown): void;
  };
  const account = internal.upsertAccount(owner, provider, address);
  internal.storeTokens(account.id, owner, { accessToken: "test-access-token", refreshToken: "refresh-token", expiresAt: Date.now() + 1e6 });
  return account;
}
const __jait_hook_1045 = async () => {
  const opened = await openDatabase(":memory:");
  sqlite = opened.sqlite;
  db = opened.db;
  migrateDatabase(sqlite);
  secrets = new UserSecretService(db, "test-secret");
  service = new EmailService(db, secrets);
  delete process.env["GMAIL_OAUTH_CLIENT_ID"];
  delete process.env["GMAIL_OAUTH_CLIENT_SECRET"];
};
const __jait_hook_1390 = () => {
  vi.restoreAllMocks();
  vi.unstubAllGlobals();
  sqlite.close();
};
/*__jait_scope_open__*/{
const context = { sessionId: "outlook-tests", actionId: "mail-action", projectRoot: "/project", requestedBy: "mcp-client", userId: "u1" };
const base = "https://graph.microsoft.com/v1.0";
let registry: ToolRegistry;
let accountId: string;
function run(name: string, args: Record<string, unknown> = {}) {
    return registry.execute(name, { accountId, ...args }, context);
  }
function mockGraph(responses: Array<[method: string, path: string, body: unknown, response: Response]>) {
    const graph = vi.fn(async (url: string, init?: RequestInit) => {
      const expected = responses.shift();
      if (!expected) throw new Error(`Unexpected Graph request: ${url}`);
      const [method, path, body, response] = expected;
      __jait_capture(0, (url), (base + path));
      __jait_capture(1, (init?.method ?? "GET"), (method));
      __jait_capture(2, (init?.redirect));
      __jait_capture(3, (init?.headers));
      __jait_capture(4, (init?.body === undefined ? undefined : JSON.parse(String(init.body))), (body));
      return response;
    });
    vi.stubGlobal("fetch", graph);
    return graph;
  }
const __jait_hook_17248 = () => {
    accountId = seedMailbox("u1", "owner@outlook.com", "outlook").id;
    registry = new ToolRegistry();
    for (const tool of createEmailTools(service)) registry.register(tool);
  };
await __jait_hook_1045();
await __jait_hook_17248();
try {
await (async()=>{

    const gmailAccount = seedMailbox("u1", "owner@gmail.com");
    const graph = mockGraph([
      ["GET", "/me/messages/sent?$select=isDraft", undefined, Response.json({ isDraft: false })],
    ]);
    __jait_capture(5, (await registry.execute("email_draft_send", { accountId, id: "draft" }, { ...context, userId: "u2" })));
    __jait_capture(6, (await run("email_draft_send", { accountId: gmailAccount.id, id: "draft" })));
    __jait_capture(7, (await run("email_conversation_draft", { id: "message", action: "forward" })));
    for (const [tool, input] of [
      ["email_conversation_draft", { id: "message", action: "reply", comment: "Thank you. Regards, Sam" }],
      ["email_draft_update", { id: "draft", patch: { body: "Hello, please review." } }],
    ] as const) {
      __jait_capture(8, (await run(tool, input)));
    }
    __jait_capture(9, (await run("email_draft_update", { id: "sent", patch: { subject: "Changed" } })));
    __jait_capture(10, (graph.mock.calls));
  
})();

} finally {
await __jait_hook_1390();
}
}

break;
}
case "tailstatic_packages_gateway_src_services_email_service_test_ts_355_3": {


let sqlite: SqliteDatabase;
let db: JaitDB;
let secrets: UserSecretService;
let service: EmailService;
function seedMailbox(owner: string, address: string, provider = "gmail") {
  const internal = service as unknown as {
    upsertAccount(owner: string, provider: string, email: string): { id: string };
    storeTokens(id: string, owner: string, tokens: unknown): void;
  };
  const account = internal.upsertAccount(owner, provider, address);
  internal.storeTokens(account.id, owner, { accessToken: "test-access-token", refreshToken: "refresh-token", expiresAt: Date.now() + 1e6 });
  return account;
}
const __jait_hook_1045 = async () => {
  const opened = await openDatabase(":memory:");
  sqlite = opened.sqlite;
  db = opened.db;
  migrateDatabase(sqlite);
  secrets = new UserSecretService(db, "test-secret");
  service = new EmailService(db, secrets);
  delete process.env["GMAIL_OAUTH_CLIENT_ID"];
  delete process.env["GMAIL_OAUTH_CLIENT_SECRET"];
};
const __jait_hook_1390 = () => {
  vi.restoreAllMocks();
  vi.unstubAllGlobals();
  sqlite.close();
};
/*__jait_scope_open__*/{
const context = { sessionId: "outlook-tests", actionId: "mail-action", projectRoot: "/project", requestedBy: "mcp-client", userId: "u1" };
const base = "https://graph.microsoft.com/v1.0";
let registry: ToolRegistry;
let accountId: string;
function run(name: string, args: Record<string, unknown> = {}) {
    return registry.execute(name, { accountId, ...args }, context);
  }
function mockGraph(responses: Array<[method: string, path: string, body: unknown, response: Response]>) {
    const graph = vi.fn(async (url: string, init?: RequestInit) => {
      const expected = responses.shift();
      if (!expected) throw new Error(`Unexpected Graph request: ${url}`);
      const [method, path, body, response] = expected;
      __jait_capture(0, (url), (base + path));
      __jait_capture(1, (init?.method ?? "GET"), (method));
      __jait_capture(2, (init?.redirect));
      __jait_capture(3, (init?.headers));
      __jait_capture(4, (init?.body === undefined ? undefined : JSON.parse(String(init.body))), (body));
      return response;
    });
    vi.stubGlobal("fetch", graph);
    return graph;
  }
const __jait_hook_17248 = () => {
    accountId = seedMailbox("u1", "owner@outlook.com", "outlook").id;
    registry = new ToolRegistry();
    for (const tool of createEmailTools(service)) registry.register(tool);
  };
await __jait_hook_1045();
await __jait_hook_17248();
try {
await (async()=>{

    const folderFields = "id,displayName,parentFolderId,childFolderCount,totalItemCount,unreadItemCount";
    const nextCursor = `${base}/me/mailFolders/root/childFolders?$skip=50`;
    const graph = mockGraph([
      ["POST", "/me/mailFolders/root/childFolders", { displayName: "Sites" }, Response.json({ id: "sites", displayName: "Sites", parentFolderId: "root" }, { status: 201 })],
      ["GET", `/me/mailFolders/root/childFolders?$top=50&$select=${folderFields}`, undefined,
        Response.json({ value: [{ id: "sites", displayName: "Sites", parentFolderId: "root" }], "@odata.nextLink": nextCursor })],
      ["GET", "/me/mailFolders/root/childFolders?$skip=50", undefined, Response.json({ value: [] })],
      ["GET", "/me/mailFolders/inbox/messages?%24top=30&%24select=id%2CconversationId%2Csubject%2CbodyPreview%2CreceivedDateTime%2CisRead%2CisDraft%2Cimportance%2CparentFolderId%2Cflag%2ChasAttachments%2Ccategories%2Cfrom%2CtoRecipients&%24orderby=receivedDateTime+desc",
        undefined, Response.json({ value: [{ id: "original" }] })],
      ["POST", "/me/messages/original/move", { destinationId: "sites" }, Response.json({ id: "moved", parentFolderId: "sites" }, { status: 201 })],
      ["PATCH", "/me/messages/moved", { isRead: false, importance: "high", flag: { flagStatus: "flagged" } },
        Response.json({ id: "moved", isRead: false, importance: "high", flag: { flagStatus: "flagged" } })],
    ]);
    __jait_capture(5, (await run("email_folder_create", { name: "Sites", parentFolderId: "root" })));
    __jait_capture(6, (await run("email_folders", { parentFolderId: "root" })), ({ ok: true, data: { folders: [{ id: "sites" }], nextCursor } }));
    __jait_capture(7, (await run("email_folders", { parentFolderId: "root", cursor: nextCursor })));
    __jait_capture(8, (await run("email_folders", { parentFolderId: "other", cursor: nextCursor })));
    await service.listMessages("u1", accountId, { folder: "inbox", limit: 30 });
    __jait_capture(9, (service.cachedInbox("u1", accountId)));
    __jait_capture(10, (await run("email_message_transfer", { id: "original", action: "move", destinationId: "sites" })));
    __jait_captureType(11, (service.cachedInbox("u1", accountId)));
    __jait_capture(12, (await run("email_message_state", { id: "moved", isRead: false, importance: "high", flagStatus: "flagged" })));
    __jait_capture(13, (graph.mock.calls));
  
})();

} finally {
await __jait_hook_1390();
}
}

break;
}
case "tailstatic_packages_gateway_src_services_email_service_test_ts_381_3": {


let sqlite: SqliteDatabase;
let db: JaitDB;
let secrets: UserSecretService;
let service: EmailService;
function seedMailbox(owner: string, address: string, provider = "gmail") {
  const internal = service as unknown as {
    upsertAccount(owner: string, provider: string, email: string): { id: string };
    storeTokens(id: string, owner: string, tokens: unknown): void;
  };
  const account = internal.upsertAccount(owner, provider, address);
  internal.storeTokens(account.id, owner, { accessToken: "test-access-token", refreshToken: "refresh-token", expiresAt: Date.now() + 1e6 });
  return account;
}
const __jait_hook_1045 = async () => {
  const opened = await openDatabase(":memory:");
  sqlite = opened.sqlite;
  db = opened.db;
  migrateDatabase(sqlite);
  secrets = new UserSecretService(db, "test-secret");
  service = new EmailService(db, secrets);
  delete process.env["GMAIL_OAUTH_CLIENT_ID"];
  delete process.env["GMAIL_OAUTH_CLIENT_SECRET"];
};
const __jait_hook_1390 = () => {
  vi.restoreAllMocks();
  vi.unstubAllGlobals();
  sqlite.close();
};
/*__jait_scope_open__*/{
const context = { sessionId: "outlook-tests", actionId: "mail-action", projectRoot: "/project", requestedBy: "mcp-client", userId: "u1" };
const base = "https://graph.microsoft.com/v1.0";
let registry: ToolRegistry;
let accountId: string;
function run(name: string, args: Record<string, unknown> = {}) {
    return registry.execute(name, { accountId, ...args }, context);
  }
function mockGraph(responses: Array<[method: string, path: string, body: unknown, response: Response]>) {
    const graph = vi.fn(async (url: string, init?: RequestInit) => {
      const expected = responses.shift();
      if (!expected) throw new Error(`Unexpected Graph request: ${url}`);
      const [method, path, body, response] = expected;
      __jait_capture(0, (url), (base + path));
      __jait_capture(1, (init?.method ?? "GET"), (method));
      __jait_capture(2, (init?.redirect));
      __jait_capture(3, (init?.headers));
      __jait_capture(4, (init?.body === undefined ? undefined : JSON.parse(String(init.body))), (body));
      return response;
    });
    vi.stubGlobal("fetch", graph);
    return graph;
  }
const __jait_hook_17248 = () => {
    accountId = seedMailbox("u1", "owner@outlook.com", "outlook").id;
    registry = new ToolRegistry();
    for (const tool of createEmailTools(service)) registry.register(tool);
  };
await __jait_hook_1045();
await __jait_hook_17248();
try {
await (async()=>{

    const graph = mockGraph([
      ["POST", "/me/messages/first/move", { destinationId: "archive" }, Response.json({ id: "moved", parentFolderId: "archive" }, { status: 201 })],
      ["POST", "/me/messages/second/move", { destinationId: "archive" }, Response.json({ error: { message: "Retry later" } }, { status: 429 })],
    ]);
    __jait_capture(5, (await run("email_message_transfer_many", { ids: ["first", "second", "third"], action: "move", destinationId: "archive" })));
    __jait_capture(6, (await run("email_message_transfer_many", { ids: ["first", "first"], action: "move", destinationId: "archive" })));
    __jait_capture(7, (graph.mock.calls));
  
})();

} finally {
await __jait_hook_1390();
}
}

break;
}
case "tailstatic_packages_gateway_src_services_email_service_test_ts_394_3": {


let sqlite: SqliteDatabase;
let db: JaitDB;
let secrets: UserSecretService;
let service: EmailService;
function seedMailbox(owner: string, address: string, provider = "gmail") {
  const internal = service as unknown as {
    upsertAccount(owner: string, provider: string, email: string): { id: string };
    storeTokens(id: string, owner: string, tokens: unknown): void;
  };
  const account = internal.upsertAccount(owner, provider, address);
  internal.storeTokens(account.id, owner, { accessToken: "test-access-token", refreshToken: "refresh-token", expiresAt: Date.now() + 1e6 });
  return account;
}
const __jait_hook_1045 = async () => {
  const opened = await openDatabase(":memory:");
  sqlite = opened.sqlite;
  db = opened.db;
  migrateDatabase(sqlite);
  secrets = new UserSecretService(db, "test-secret");
  service = new EmailService(db, secrets);
  delete process.env["GMAIL_OAUTH_CLIENT_ID"];
  delete process.env["GMAIL_OAUTH_CLIENT_SECRET"];
};
const __jait_hook_1390 = () => {
  vi.restoreAllMocks();
  vi.unstubAllGlobals();
  sqlite.close();
};
/*__jait_scope_open__*/{
const context = { sessionId: "outlook-tests", actionId: "mail-action", projectRoot: "/project", requestedBy: "mcp-client", userId: "u1" };
const base = "https://graph.microsoft.com/v1.0";
let registry: ToolRegistry;
let accountId: string;
function run(name: string, args: Record<string, unknown> = {}) {
    return registry.execute(name, { accountId, ...args }, context);
  }
function mockGraph(responses: Array<[method: string, path: string, body: unknown, response: Response]>) {
    const graph = vi.fn(async (url: string, init?: RequestInit) => {
      const expected = responses.shift();
      if (!expected) throw new Error(`Unexpected Graph request: ${url}`);
      const [method, path, body, response] = expected;
      __jait_capture(0, (url), (base + path));
      __jait_capture(1, (init?.method ?? "GET"), (method));
      __jait_capture(2, (init?.redirect));
      __jait_capture(3, (init?.headers));
      __jait_capture(4, (init?.body === undefined ? undefined : JSON.parse(String(init.body))), (body));
      return response;
    });
    vi.stubGlobal("fetch", graph);
    return graph;
  }
const __jait_hook_17248 = () => {
    accountId = seedMailbox("u1", "owner@outlook.com", "outlook").id;
    registry = new ToolRegistry();
    for (const tool of createEmailTools(service)) registry.register(tool);
  };
await __jait_hook_1045();
await __jait_hook_17248();
try {
await (async()=>{

    const disposable = fileURLToPath(new URL("../../../../../.jait/artifacts/disposable/", __jait_original_url));
    await mkdir(disposable, { recursive: true });
    const fixture = await mkdtemp(join(disposable, "outlook-attachment-"));
    const projectRoot = join(fixture, "project");
    const attachments = "/me/messages/received/attachments";
    const metadata = { id: "pdf", name: "plan.pdf", size: 12, contentType: "application/pdf", "@odata.type": "#microsoft.graph.fileAttachment" };
    const content = Buffer.from("%PDF-fixture");
    const path = ".jait/artifacts/plan.pdf";
    try {
      await mkdir(projectRoot);
      await writeFile(join(fixture, "outside.pdf"), "not in project");
      await symlink(join(fixture, "outside.pdf"), join(projectRoot, "escape.pdf"));
      const surfaces = new SurfaceRegistry();
      surfaces.register({ type: "filesystem", create: (id) => new FileSystemSurface(id) });
      registry = new ToolRegistry();
      for (const tool of createEmailTools(service, undefined, surfaces)) registry.register(tool);
      const graph = mockGraph([
        ["GET", `${attachments}?$top=25&$select=id,name,size,contentType,isInline`, undefined, Response.json({ value: [metadata] })],
        ["GET", `${attachments}/pdf?$select=id,name,size,contentType,isInline`, undefined, Response.json(metadata)],
        ["GET", `${attachments}/pdf/$value`, undefined, new Response(content)],
        ["GET", "/me/messages/draft?$select=isDraft", undefined, Response.json({ isDraft: true })],
        ["POST", "/me/messages/draft/attachments", { "@odata.type": "#microsoft.graph.fileAttachment", name: "plan.pdf", contentBytes: content.toString("base64") },
          Response.json({ ...metadata, id: "draft-pdf" }, { status: 201 })],
        ["GET", "/me/messages/draft?$select=isDraft", undefined, Response.json({ isDraft: true })],
        ["DELETE", "/me/messages/draft/attachments/draft-pdf", undefined, new Response(null, { status: 204 })],
      ]);
      function transfer(name: string, args: Record<string, unknown>) {
        return registry.execute(name, { accountId, ...args }, { ...context, projectRoot });
      }
      __jait_capture(5, (await transfer("email_attachments", { id: "received" })));
      __jait_capture(6, (await transfer("email_attachment_save", { id: "received", attachmentId: "pdf", path: "../outside.pdf" })));
      __jait_capture(7, (await transfer("email_attachment_save", { id: "received", attachmentId: "pdf", path })), ({ ok: true, data: { path, size: 12 } }));
      __jait_capture(8, (await readFile(join(projectRoot, path))), (content));
      __jait_capture(9, (await transfer("email_draft_attachment_add", { id: "draft", path: "escape.pdf" })));
      __jait_capture(10, (await transfer("email_draft_attachment_add", { id: "draft", path })));
      __jait_capture(11, (await transfer("email_draft_attachment_remove", { id: "draft", attachmentId: "draft-pdf" })));
      __jait_capture(12, (graph.mock.calls));
    } finally {
      await rm(fixture, { recursive: true, force: true });
    }
  
})();

} finally {
await __jait_hook_1390();
}
}

break;
}
case "tailstatic_packages_gateway_src_services_email_service_test_ts_439_3": {


let sqlite: SqliteDatabase;
let db: JaitDB;
let secrets: UserSecretService;
let service: EmailService;
function seedMailbox(owner: string, address: string, provider = "gmail") {
  const internal = service as unknown as {
    upsertAccount(owner: string, provider: string, email: string): { id: string };
    storeTokens(id: string, owner: string, tokens: unknown): void;
  };
  const account = internal.upsertAccount(owner, provider, address);
  internal.storeTokens(account.id, owner, { accessToken: "test-access-token", refreshToken: "refresh-token", expiresAt: Date.now() + 1e6 });
  return account;
}
const __jait_hook_1045 = async () => {
  const opened = await openDatabase(":memory:");
  sqlite = opened.sqlite;
  db = opened.db;
  migrateDatabase(sqlite);
  secrets = new UserSecretService(db, "test-secret");
  service = new EmailService(db, secrets);
  delete process.env["GMAIL_OAUTH_CLIENT_ID"];
  delete process.env["GMAIL_OAUTH_CLIENT_SECRET"];
};
const __jait_hook_1390 = () => {
  vi.restoreAllMocks();
  vi.unstubAllGlobals();
  sqlite.close();
};
/*__jait_scope_open__*/{
const context = { sessionId: "outlook-tests", actionId: "mail-action", projectRoot: "/project", requestedBy: "mcp-client", userId: "u1" };
const base = "https://graph.microsoft.com/v1.0";
let registry: ToolRegistry;
let accountId: string;
function run(name: string, args: Record<string, unknown> = {}) {
    return registry.execute(name, { accountId, ...args }, context);
  }
function mockGraph(responses: Array<[method: string, path: string, body: unknown, response: Response]>) {
    const graph = vi.fn(async (url: string, init?: RequestInit) => {
      const expected = responses.shift();
      if (!expected) throw new Error(`Unexpected Graph request: ${url}`);
      const [method, path, body, response] = expected;
      __jait_capture(0, (url), (base + path));
      __jait_capture(1, (init?.method ?? "GET"), (method));
      __jait_capture(2, (init?.redirect));
      __jait_capture(3, (init?.headers));
      __jait_capture(4, (init?.body === undefined ? undefined : JSON.parse(String(init.body))), (body));
      return response;
    });
    vi.stubGlobal("fetch", graph);
    return graph;
  }
const __jait_hook_17248 = () => {
    accountId = seedMailbox("u1", "owner@outlook.com", "outlook").id;
    registry = new ToolRegistry();
    for (const tool of createEmailTools(service)) registry.register(tool);
  };
await __jait_hook_1045();
await __jait_hook_17248();
try {
await (async()=>{

    const path = "/me/mailFolders/inbox/messageRules";
    const rule = { displayName: "File site plans", sequence: 1, isEnabled: true,
      conditions: { subjectContains: ["Site plan"] }, actions: { moveToFolder: "sites", stopProcessingRules: true } };
    const graph = mockGraph([
      ["POST", path, rule, Response.json({ id: "rule", ...rule }, { status: 201 })],
      ["GET", path, undefined, Response.json({ value: [{ id: "rule", ...rule }] })],
      ["PATCH", `${path}/rule`, { isEnabled: false, sequence: 2 }, Response.json({ id: "rule", ...rule, isEnabled: false, sequence: 2 })],
      ["DELETE", `${path}/rule`, undefined, new Response(null, { status: 204 })],
      ["GET", path, undefined, Response.json({ error: { message: "Access denied" } }, { status: 403 })],
    ]);
    __jait_capture(5, (registry.listForMcp().map(tool => tool.name)));
    __jait_capture(6, (registry.get("email_rule_create")?.defaultConsentLevel));
    __jait_capture(7, ((await createJaitCatalogTool(registry).execute({ pageId: "email", toolOffset: 15 }, context)).ok));
    __jait_capture(8, (await run("email_rule_create", { rule })));
    __jait_capture(9, (await run("email_rules")));
    __jait_capture(10, (await run("email_rule_update", { ruleId: "rule", patch: { isEnabled: false, sequence: 2 } })));
    __jait_capture(11, (await run("email_rule_delete", { ruleId: "rule" })));
    __jait_capture(12, (await run("email_rules")));
    __jait_capture(13, (await run("email_rule_create", { rule: { ...rule, actions: {} } })));
    __jait_capture(14, (graph.mock.calls));

    service.saveAppCredentials("u1", "outlook", { clientId: "cid", clientSecret: "secret" });
    const { authUrl } = service.startConnect({ provider: "outlook", userId: "u1", redirectUri: "http://x/cb" });
    __jait_capture(15, (new URL(authUrl).searchParams.get("scope")));
  
})();

} finally {
await __jait_hook_1390();
}
}

break;
}
default: throw new Error('unknown tailstatic fixture');
 }
 return __jait_observations;
}
