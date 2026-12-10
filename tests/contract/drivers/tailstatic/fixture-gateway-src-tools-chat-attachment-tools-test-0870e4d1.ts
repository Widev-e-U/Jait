// Translated fixture from packages/gateway/src/tools/chat-attachment-tools.test.ts; expected literals are in tail_static.rs.
import { mkdir, mkdtemp, readFile, rm } from "node:fs/promises";
import { resolve } from "node:path";

import type { AppConfig } from "../../../../packages/gateway/src/config.js";
import { migrateDatabase, openDatabase } from "../../../../packages/gateway/src/db/index.js";
import type { McpServerRef } from "../../../../packages/gateway/src/providers/contracts.js";
import { registerMcpRoutes } from "../../../../packages/gateway/src/routes/mcp-server.js";
import { grantChatAttachmentAccess } from "../../../../packages/gateway/src/security/chat-attachment-access.js";
import { ProjectService } from "../../../../packages/gateway/src/services/projects.js";
import { SessionService } from "../../../../packages/gateway/src/services/sessions.js";
import { FileSystemSurfaceFactory } from "../../../../packages/gateway/src/surfaces/filesystem.js";
import { SurfaceRegistry } from "../../../../packages/gateway/src/surfaces/registry.js";
import { chatAttachmentPreview, createChatAttachmentTools } from "../../../../packages/gateway/src/tools/chat-attachment-tools.js";
import type { ToolContext } from "../../../../packages/gateway/src/tools/contracts.js";
import { ToolRegistry } from "../../../../packages/gateway/src/tools/registry.js";
import { createRequire as __jait_createRequire } from 'node:module';
import { observe as __jait_observe } from '../tailtransport.ts';
import { mkdir as __jait_mkdir } from 'node:fs/promises';
import { fileURLToPath as __jait_fileURLToPath } from 'node:url';
const __jait_original_url=new URL("../../../../packages/gateway/src/tools/chat-attachment-tools.test.ts",import.meta.url).href;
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
case "tailstatic_packages_gateway_src_tools_chat_attachment_tools_test_ts_53_3": {

const { default: Fastify } = await import((typeof Bun!=="undefined"?Bun.resolveSync("fastify", __jait_original_dir):__jait_require.resolve("fastify")));
const artifacts = resolve(__jait_original_dir, "../../../../.jait/artifacts");
const secret = "chat-attachment-test-secret";
const binary = Buffer.from([0x50, 0x4b, 0x03, 0x04, 0, 0xff, 0x0d, 0x0a]);
const text = `date;kWh\r\n${"2026-01-01;0.0\r\n".repeat(65_000)}2026-12-31;7.25\r\n`;
const csv = { type: "attachment", name: "meter.csv", mimeType: "text/csv", data: Buffer.from(text).toString("base64") };
const archive = { type: "attachment", name: "../../backup.zip", mimeType: "application/zip", data: `data:application/zip;base64,${binary.toString("base64")}` };
const textKey = { messageId: "upload-one", index: 1 };
const archiveKey = { messageId: "upload-one", index: 2 };
let database: Awaited<ReturnType<typeof openDatabase>>;
let sessions: SessionService;
let registry: ToolRegistry;
let context: ToolContext;
let anotherChat: string;
const __jait_hook_1807 = async () => {
  database = await openDatabase(":memory:");
  migrateDatabase(database.sqlite);
  sessions = new SessionService(database.db);
  const chat = sessions.create({ userId: "owner" });
  anotherChat = sessions.create({ userId: "owner" }).id;
  context = { userId: "owner", sessionId: chat.id, actionId: "action", projectRoot: artifacts, requestedBy: "test" };
  const insert = database.sqlite.prepare("INSERT INTO messages (id, session_id, role, content, segments, created_at) VALUES (?, ?, ?, '', ?, ?)");
  insert.run(textKey.messageId, chat.id, "user", JSON.stringify([{ type: "text", text: "Please analyze" }, csv, archive]), "2026-11-01T00:00:00Z");
  insert.run("upload-two", chat.id, "user", JSON.stringify(["legacy string", { ...csv, data: Buffer.from("ab😀c\r\n").toString("base64") }]), "2026-11-02T00:00:00Z");
  insert.run("other-upload", anotherChat, "user", JSON.stringify([csv]), "2026-11-01T00:00:00Z");
  const surfaces = new SurfaceRegistry();
  surfaces.register(new FileSystemSurfaceFactory());
  registry = new ToolRegistry();
  for (const tool of createChatAttachmentTools(database.sqlite, surfaces, new ProjectService(database.db))) registry.register(tool);
};
const __jait_hook_3013 = () => database.sqlite.close();
/*__jait_scope_open__*/{
await __jait_hook_1807();
try {
await (async()=>{

    const list = await registry.get("chat.attachment.list")!.execute({}, context);
    __jait_capture(0, (list), ({ ok: true, data: { attachments: [
      { messageId: "upload-two", index: 1 }, { ...textKey, name: "meter.csv" }, { ...archiveKey, name: "../../backup.zip" },
    ] } }));
    __jait_capture(1, (JSON.stringify(list)), (csv.data));
    const read = registry.get("chat.attachment.read")!;
    const query = "2026-12-31";
    __jait_capture(2, (await read.execute({ ...textKey, query }, context)), ({ ok: true, data: {
      content: "2026-12-31;7.25\r\n", offset: text.indexOf(query), size: text.length, nextOffset: null,
    } }));
    __jait_capture(3, (await read.execute({ ...textKey, limit: 10 }, context)));
    const small = { messageId: "upload-two", index: 1, limit: 3 };
    __jait_capture(4, (await read.execute(small, context)));
    __jait_capture(5, (await read.execute({ ...small, offset: 2 }, context)));
    __jait_capture(6, (chatAttachmentPreview(csv)));
    __jait_capture(7, (chatAttachmentPreview(csv)));
  
})();

} finally {
await __jait_hook_3013();
}
}

break;
}
case "tailstatic_packages_gateway_src_tools_chat_attachment_tools_test_ts_72_3": {

const { default: Fastify } = await import((typeof Bun!=="undefined"?Bun.resolveSync("fastify", __jait_original_dir):__jait_require.resolve("fastify")));
const artifacts = resolve(__jait_original_dir, "../../../../.jait/artifacts");
const secret = "chat-attachment-test-secret";
const binary = Buffer.from([0x50, 0x4b, 0x03, 0x04, 0, 0xff, 0x0d, 0x0a]);
const text = `date;kWh\r\n${"2026-01-01;0.0\r\n".repeat(65_000)}2026-12-31;7.25\r\n`;
const csv = { type: "attachment", name: "meter.csv", mimeType: "text/csv", data: Buffer.from(text).toString("base64") };
const archive = { type: "attachment", name: "../../backup.zip", mimeType: "application/zip", data: `data:application/zip;base64,${binary.toString("base64")}` };
const textKey = { messageId: "upload-one", index: 1 };
const archiveKey = { messageId: "upload-one", index: 2 };
let database: Awaited<ReturnType<typeof openDatabase>>;
let sessions: SessionService;
let registry: ToolRegistry;
let context: ToolContext;
let anotherChat: string;
const __jait_hook_1807 = async () => {
  database = await openDatabase(":memory:");
  migrateDatabase(database.sqlite);
  sessions = new SessionService(database.db);
  const chat = sessions.create({ userId: "owner" });
  anotherChat = sessions.create({ userId: "owner" }).id;
  context = { userId: "owner", sessionId: chat.id, actionId: "action", projectRoot: artifacts, requestedBy: "test" };
  const insert = database.sqlite.prepare("INSERT INTO messages (id, session_id, role, content, segments, created_at) VALUES (?, ?, ?, '', ?, ?)");
  insert.run(textKey.messageId, chat.id, "user", JSON.stringify([{ type: "text", text: "Please analyze" }, csv, archive]), "2026-11-01T00:00:00Z");
  insert.run("upload-two", chat.id, "user", JSON.stringify(["legacy string", { ...csv, data: Buffer.from("ab😀c\r\n").toString("base64") }]), "2026-11-02T00:00:00Z");
  insert.run("other-upload", anotherChat, "user", JSON.stringify([csv]), "2026-11-01T00:00:00Z");
  const surfaces = new SurfaceRegistry();
  surfaces.register(new FileSystemSurfaceFactory());
  registry = new ToolRegistry();
  for (const tool of createChatAttachmentTools(database.sqlite, surfaces, new ProjectService(database.db))) registry.register(tool);
};
const __jait_hook_3013 = () => database.sqlite.close();
/*__jait_scope_open__*/{
await __jait_hook_1807();
try {
await (async()=>{

    const read = registry.get("chat.attachment.read")!;
    __jait_capture(0, (await read.execute(archiveKey, context)));
    __jait_capture(1, (await read.execute({ ...archiveKey, encoding: "base64", limit: 4, offset: 4 }, context)), ({ data: {
      content: binary.subarray(4).toString("base64"), offset: 4, size: binary.length, nextOffset: null,
    } }));
    await mkdir(artifacts, { recursive: true });
    const projectRoot = await mkdtemp(resolve(artifacts, "chat-attachments-test-"));
    try {
      const save = registry.get("chat.attachment.save")!;
      __jait_capture(2, (save.defaultConsentLevel));
      const result = await save.execute(archiveKey, { ...context, projectRoot });
      __jait_capture(3, (result), ({ ok: true, data: { size: binary.length, mimeType: "application/zip" } }));
      const path = (result.data as { path: string }).path;
      __jait_capture(4, (path), (resolve(projectRoot, ".jait/artifacts/chat-attachments")));
      __jait_capture(5, (path));
      __jait_capture(6, (await readFile(path)), (binary));
    } finally {
      await rm(projectRoot, { recursive: true, force: true });
    }
  
})();

} finally {
await __jait_hook_3013();
}
}

break;
}
case "tailstatic_packages_gateway_src_tools_chat_attachment_tools_test_ts_94_3": {

const { default: Fastify } = await import((typeof Bun!=="undefined"?Bun.resolveSync("fastify", __jait_original_dir):__jait_require.resolve("fastify")));
const artifacts = resolve(__jait_original_dir, "../../../../.jait/artifacts");
const secret = "chat-attachment-test-secret";
const binary = Buffer.from([0x50, 0x4b, 0x03, 0x04, 0, 0xff, 0x0d, 0x0a]);
const text = `date;kWh\r\n${"2026-01-01;0.0\r\n".repeat(65_000)}2026-12-31;7.25\r\n`;
const csv = { type: "attachment", name: "meter.csv", mimeType: "text/csv", data: Buffer.from(text).toString("base64") };
const archive = { type: "attachment", name: "../../backup.zip", mimeType: "application/zip", data: `data:application/zip;base64,${binary.toString("base64")}` };
const textKey = { messageId: "upload-one", index: 1 };
const archiveKey = { messageId: "upload-one", index: 2 };
let database: Awaited<ReturnType<typeof openDatabase>>;
let sessions: SessionService;
let registry: ToolRegistry;
let context: ToolContext;
let anotherChat: string;
const __jait_hook_1807 = async () => {
  database = await openDatabase(":memory:");
  migrateDatabase(database.sqlite);
  sessions = new SessionService(database.db);
  const chat = sessions.create({ userId: "owner" });
  anotherChat = sessions.create({ userId: "owner" }).id;
  context = { userId: "owner", sessionId: chat.id, actionId: "action", projectRoot: artifacts, requestedBy: "test" };
  const insert = database.sqlite.prepare("INSERT INTO messages (id, session_id, role, content, segments, created_at) VALUES (?, ?, ?, '', ?, ?)");
  insert.run(textKey.messageId, chat.id, "user", JSON.stringify([{ type: "text", text: "Please analyze" }, csv, archive]), "2026-11-01T00:00:00Z");
  insert.run("upload-two", chat.id, "user", JSON.stringify(["legacy string", { ...csv, data: Buffer.from("ab😀c\r\n").toString("base64") }]), "2026-11-02T00:00:00Z");
  insert.run("other-upload", anotherChat, "user", JSON.stringify([csv]), "2026-11-01T00:00:00Z");
  const surfaces = new SurfaceRegistry();
  surfaces.register(new FileSystemSurfaceFactory());
  registry = new ToolRegistry();
  for (const tool of createChatAttachmentTools(database.sqlite, surfaces, new ProjectService(database.db))) registry.register(tool);
};
const __jait_hook_3013 = () => database.sqlite.close();
/*__jait_scope_open__*/{
await __jait_hook_1807();
try {
await (async()=>{

    const read = registry.get("chat.attachment.read")!;
    __jait_capture(0, (await read.execute(textKey, { ...context, sessionId: anotherChat })));
    __jait_capture(1, (await read.execute(textKey, { ...context, userId: "other" })));
    __jait_capture(2, (await read.execute({ ...textKey, limit: 50_000 }, context)));
    const app = Fastify();
    registerMcpRoutes(app, { toolRegistry: registry, sessionService: sessions,
      config: { host: "127.0.0.1", port: 3000, jwtSecret: secret } as AppConfig });
    const servers: McpServerRef[] = [{ name: "jait", transport: "http" }];
    grantChatAttachmentAccess(servers, secret, context.sessionId, "owner", context.projectRoot);
    const headers = servers[0]!.headers;
    const call = async (sessionId: string, projectRoot: string, authHeaders?: Record<string, string>) => {
      const query = new URLSearchParams({ sessionId, projectRoot, toolSet: "deferred" });
      return (await app.inject({ method: "POST", url: `/mcp?${query}`, headers: authHeaders,
        payload: { jsonrpc: "2.0", id: 1, method: "tools/call", params: { name: "chat_attachment_list", arguments: {} } },
      })).json();
    };
    try {
      __jait_capture(3, ((await call(context.sessionId, context.projectRoot)).result.isError));
      __jait_capture(4, ((await call(anotherChat, context.projectRoot, headers)).result.isError));
      __jait_capture(5, ((await call(context.sessionId, "/different-root", headers)).result.isError));
      const response = await call(context.sessionId, context.projectRoot, headers);
      __jait_capture(6, (response.result.isError));
      __jait_capture(7, (JSON.stringify(response.result)));
    } finally {
      await app.close();
    }
  
})();

} finally {
await __jait_hook_3013();
}
}

break;
}
default: throw new Error('unknown tailstatic fixture');
 }
 return __jait_observations;
}
