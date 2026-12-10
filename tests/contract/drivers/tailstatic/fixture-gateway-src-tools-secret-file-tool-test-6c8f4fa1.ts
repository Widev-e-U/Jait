// Translated fixture from packages/gateway/src/tools/secret-file-tool.test.ts; expected literals are in tail_static.rs.
import { mkdir, mkdtemp, readFile, rm, stat, symlink, writeFile } from "node:fs/promises";
import { join, resolve } from "node:path";

import type { AppConfig } from "../../../../packages/gateway/src/config.js";
import { migrateDatabase, openDatabase } from "../../../../packages/gateway/src/db/index.js";
import { registerSecretRoutes } from "../../../../packages/gateway/src/routes/secrets.js";
import { signAuthToken } from "../../../../packages/gateway/src/security/http-auth.js";
import { SecretInputService } from "../../../../packages/gateway/src/services/secret-input.js";
import { UserSecretService } from "../../../../packages/gateway/src/services/user-secrets.js";
import { UserService } from "../../../../packages/gateway/src/services/users.js";
import { createSecretFileTool } from "../../../../packages/gateway/src/tools/secret-file-tool.js";
import { vi } from '../tailmock.ts';
import { createRequire as __jait_createRequire } from 'node:module';
import { observe as __jait_observe } from '../tailtransport.ts';
import { mkdir as __jait_mkdir } from 'node:fs/promises';
import { fileURLToPath as __jait_fileURLToPath } from 'node:url';
const __jait_original_url=new URL("../../../../packages/gateway/src/tools/secret-file-tool.test.ts",import.meta.url).href;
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
case "tailstatic_packages_gateway_src_tools_secret_file_tool_test_ts_51_1": {

const { default: Fastify } = await import((typeof Bun!=="undefined"?Bun.resolveSync("fastify", __jait_original_dir):__jait_require.resolve("fastify")));
const cleanups: (() => unknown | Promise<unknown>)[] = [];
async function setup() {
  const disposable = resolve(__jait_original_dir, "../../../../.jait/artifacts/disposable");
  await mkdir(disposable, { recursive: true });
  const projectRoot = await mkdtemp(join(disposable, "secret-file-test-"));
  cleanups.push(() => rm(projectRoot, { recursive: true, force: true }));
  const { db, sqlite } = await openDatabase(":memory:");
  cleanups.push(() => sqlite.close());
  migrateDatabase(sqlite);
  const users = new UserService(db);
  const owner = users.createUser("owner", "password123");
  const other = users.createUser("other", "password123");
  const jwtSecret = "test-jwt-secret";
  const ownerToken = await signAuthToken({ id: owner.id, username: owner.username }, jwtSecret);
  const otherToken = await signAuthToken({ id: other.id, username: other.username }, jwtSecret);
  const secretInput = new SecretInputService({ defaultTimeoutMs: 2000 });
  const vault = new UserSecretService(db, jwtSecret);
  const app = Fastify();
  cleanups.push(() => app.close());
  registerSecretRoutes(app, { jwtSecret } as AppConfig, secretInput, vault);
  const tool = createSecretFileTool(secretInput, vault, users);
  const context = { projectRoot, userId: owner.id, sessionId: "chat", actionId: "action", requestedBy: "agent" };
  const pendingRequest = async () => {
    await vi.waitFor(() => __jait_capture(0, (secretInput.listPending("chat", owner.id))));
    return secretInput.listPending("chat", owner.id)[0]!;
  };
  const submit = (id: string, payload: object, bearer = ownerToken) => app.inject({
    method: "POST", url: `/api/secrets/requests/${id}/submit`, headers: { authorization: `Bearer ${bearer}` }, payload,
  });
  return { context, tool, pendingRequest, submit, otherToken, vault, secretInput };
}
const __jait_hook_752 = async () => {
  vi.unstubAllEnvs();
  for (const cleanup of cleanups.splice(0).reverse()) await cleanup();
};
/*__jait_source_gate__ runIf process.platform === "linux" */

try {
await (async()=>{

  const { context, tool, pendingRequest, submit, otherToken, vault } = await setup();
  const value = 'fake-api-key-with-"quotes"';
  const write = tool.execute({ path: "config.json", jsonPointer: "/auth/key", vaultKey: "analytics" }, context);
  const request = await pendingRequest();
  __jait_capture(1, (JSON.stringify(request)), (value));
  __jait_capture(2, ((await submit(request.id, { value, remember: true }, otherToken)).statusCode));
  __jait_capture(3, ((await submit(request.id, { value: "two\nlines", remember: true })).statusCode));
  __jait_capture(4, (vault.list(context.userId)));
  const response = await submit(request.id, { value, remember: true });
  __jait_capture(5, (response.json()));
  const result = await write;
  __jait_capture(6, (result.ok));
  __jait_capture(7, (JSON.stringify(result)), (value));
  const filename = join(context.projectRoot, "config.json");
  __jait_capture(8, (JSON.parse(await readFile(filename, "utf8"))), ({ auth: { key: value } }));
  __jait_capture(9, ((await stat(filename)).mode & 0o777));

  const reuse = tool.execute({ path: "key.txt", vaultKey: "analytics" }, context);
  const saved = await pendingRequest();
  __jait_capture(10, (saved.savedSecretId), (vault.list(context.userId)[0]?.id));
  __jait_capture(11, ((await submit(saved.id, { useSaved: true })).json()));
  __jait_capture(12, ((await reuse).ok));
  __jait_capture(13, (await readFile(join(context.projectRoot, "key.txt"), "utf8")), (value));

})();

} finally {
await __jait_hook_752();
}


break;
}
case "tailstatic_packages_gateway_src_tools_secret_file_tool_test_ts_77_1": {

const { default: Fastify } = await import((typeof Bun!=="undefined"?Bun.resolveSync("fastify", __jait_original_dir):__jait_require.resolve("fastify")));
const cleanups: (() => unknown | Promise<unknown>)[] = [];
async function setup() {
  const disposable = resolve(__jait_original_dir, "../../../../.jait/artifacts/disposable");
  await mkdir(disposable, { recursive: true });
  const projectRoot = await mkdtemp(join(disposable, "secret-file-test-"));
  cleanups.push(() => rm(projectRoot, { recursive: true, force: true }));
  const { db, sqlite } = await openDatabase(":memory:");
  cleanups.push(() => sqlite.close());
  migrateDatabase(sqlite);
  const users = new UserService(db);
  const owner = users.createUser("owner", "password123");
  const other = users.createUser("other", "password123");
  const jwtSecret = "test-jwt-secret";
  const ownerToken = await signAuthToken({ id: owner.id, username: owner.username }, jwtSecret);
  const otherToken = await signAuthToken({ id: other.id, username: other.username }, jwtSecret);
  const secretInput = new SecretInputService({ defaultTimeoutMs: 2000 });
  const vault = new UserSecretService(db, jwtSecret);
  const app = Fastify();
  cleanups.push(() => app.close());
  registerSecretRoutes(app, { jwtSecret } as AppConfig, secretInput, vault);
  const tool = createSecretFileTool(secretInput, vault, users);
  const context = { projectRoot, userId: owner.id, sessionId: "chat", actionId: "action", requestedBy: "agent" };
  const pendingRequest = async () => {
    await vi.waitFor(() => __jait_capture(0, (secretInput.listPending("chat", owner.id))));
    return secretInput.listPending("chat", owner.id)[0]!;
  };
  const submit = (id: string, payload: object, bearer = ownerToken) => app.inject({
    method: "POST", url: `/api/secrets/requests/${id}/submit`, headers: { authorization: `Bearer ${bearer}` }, payload,
  });
  return { context, tool, pendingRequest, submit, otherToken, vault, secretInput };
}
const __jait_hook_752 = async () => {
  vi.unstubAllEnvs();
  for (const cleanup of cleanups.splice(0).reverse()) await cleanup();
};
/*__jait_source_gate__ runIf process.platform === "linux" */

try {
await (async()=>{

  const { context, tool, pendingRequest, submit, secretInput } = await setup();
  const filename = join(context.projectRoot, "config.json");
  await writeFile(filename, '{"key":"original"}');
  await symlink(filename, join(context.projectRoot, "link.json"));
  for (const path of ["link.json", "../escaped.json", ".git/config"]) {
    __jait_capture(1, ((await tool.execute({ path, jsonPointer: "/key", vaultKey: "analytics" }, context)).ok));
  }
  __jait_capture(2, (secretInput.listPending()));
  const write = tool.execute({ path: "config.json", jsonPointer: "/key", vaultKey: "analytics" }, context);
  const request = await pendingRequest();
  await writeFile(filename, '{"key":"edited"}');
  await submit(request.id, { value: "new-key" });
  __jait_capture(3, ((await write).ok));
  __jait_capture(4, (await readFile(filename, "utf8")));

})();

} finally {
await __jait_hook_752();
}


break;
}
case "tailstatic_packages_gateway_src_tools_secret_file_tool_test_ts_94_1": {

const { default: Fastify } = await import((typeof Bun!=="undefined"?Bun.resolveSync("fastify", __jait_original_dir):__jait_require.resolve("fastify")));
const cleanups: (() => unknown | Promise<unknown>)[] = [];
async function setup() {
  const disposable = resolve(__jait_original_dir, "../../../../.jait/artifacts/disposable");
  await mkdir(disposable, { recursive: true });
  const projectRoot = await mkdtemp(join(disposable, "secret-file-test-"));
  cleanups.push(() => rm(projectRoot, { recursive: true, force: true }));
  const { db, sqlite } = await openDatabase(":memory:");
  cleanups.push(() => sqlite.close());
  migrateDatabase(sqlite);
  const users = new UserService(db);
  const owner = users.createUser("owner", "password123");
  const other = users.createUser("other", "password123");
  const jwtSecret = "test-jwt-secret";
  const ownerToken = await signAuthToken({ id: owner.id, username: owner.username }, jwtSecret);
  const otherToken = await signAuthToken({ id: other.id, username: other.username }, jwtSecret);
  const secretInput = new SecretInputService({ defaultTimeoutMs: 2000 });
  const vault = new UserSecretService(db, jwtSecret);
  const app = Fastify();
  cleanups.push(() => app.close());
  registerSecretRoutes(app, { jwtSecret } as AppConfig, secretInput, vault);
  const tool = createSecretFileTool(secretInput, vault, users);
  const context = { projectRoot, userId: owner.id, sessionId: "chat", actionId: "action", requestedBy: "agent" };
  const pendingRequest = async () => {
    await vi.waitFor(() => __jait_capture(0, (secretInput.listPending("chat", owner.id))));
    return secretInput.listPending("chat", owner.id)[0]!;
  };
  const submit = (id: string, payload: object, bearer = ownerToken) => app.inject({
    method: "POST", url: `/api/secrets/requests/${id}/submit`, headers: { authorization: `Bearer ${bearer}` }, payload,
  });
  return { context, tool, pendingRequest, submit, otherToken, vault, secretInput };
}
const __jait_hook_752 = async () => {
  vi.unstubAllEnvs();
  for (const cleanup of cleanups.splice(0).reverse()) await cleanup();
};
/*__jait_source_gate__ runIf process.platform === "linux" */

try {
await (async()=>{

  const { context, tool, pendingRequest, submit } = await setup();
  vi.stubEnv("JAIT_STATE_DIR", context.projectRoot);
  const filename = join(context.projectRoot, "mcp-servers.json");
  const server = { id: "artificialanalysis", transport: "streamable-http", url: "https://mcp.artificialanalysis.ai/mcp" };
  const other = { id: "other", transport: "stdio", command: "example" };
  await writeFile(filename, JSON.stringify({ servers: [other, server] }));
  const write = tool.execute({ mcpServerId: server.id, mcpHeader: "x-api-key", vaultKey: "analytics" }, context);
  const request = await pendingRequest();
  __jait_capture(1, (request.prompt), (server.url));
  await submit(request.id, { value: "sample-key" });
  __jait_capture(2, ((await write).ok));
  __jait_capture(3, (JSON.parse(await readFile(filename, "utf8"))), ({ servers: [other, { ...server, rejectHeaderRedirects: true, headers: { "x-api-key": "sample-key" } }] }));

})();

} finally {
await __jait_hook_752();
}


break;
}
default: throw new Error('unknown tailstatic fixture');
 }
 return __jait_observations;
}
