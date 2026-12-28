// Translated fixture from packages/gateway/src/routes/meeting-recordings.test.ts; expected literals are in tail_static.rs.
import { meetingProvider } from "../../../../packages/gateway/src/meetings/provider.js";
import { loadConfig } from "../../../../packages/gateway/src/config.js";
import { randomUUID } from "node:crypto";

import { createMeetingRecordingApi } from "../../../../packages/api-client/src/meeting-recordings.js";
import { migrateDatabase, openDatabase, type SqliteDatabase } from "../../../../packages/gateway/src/db/connection.js";
import { readMeetingConfiguration, saveMeetingConfiguration } from "../../../../packages/gateway/src/meetings/configuration.js";
import { learnFromDictation } from "../../../../packages/gateway/src/meetings/voice-profile.js";
import { MeetingEndpoints, meetingEndpoint } from "../../../../packages/gateway/src/meetings/endpoints.js";
import { signAuthToken } from "../../../../packages/gateway/src/security/http-auth.js";
import { UserSecretService } from "../../../../packages/gateway/src/services/user-secrets.js";
import { UserService } from "../../../../packages/gateway/src/services/users.js";
import { registerMeetingRecordingRoutes } from "../../../../packages/gateway/src/routes/meeting-recordings.js";
import { vi } from '../tailmock.ts';
import { createRequire as __jait_createRequire } from 'node:module';
import { observe as __jait_observe } from '../tailtransport.ts';
import { mkdir as __jait_mkdir } from 'node:fs/promises';
import { fileURLToPath as __jait_fileURLToPath } from 'node:url';
const __jait_original_url=new URL("../../../../packages/gateway/src/routes/meeting-recordings.test.ts",import.meta.url).href;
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
case "tailstatic_packages_gateway_src_routes_meeting_recordings_test_ts_61_3": {

const { default: Fastify } = await import((typeof Bun!=="undefined"?Bun.resolveSync("fastify", __jait_original_dir):__jait_require.resolve("fastify")));
const jwtSecret = "meeting-test-private-key";
const settings = { parakeetUrl: "http://127.0.0.1:18170",
  obsidianUrl: "http://127.0.0.1:18171", obsidianVault: "Test vault", obsidianToken: "test-token" };
/*__jait_scope_open__*/{
let sqlite: SqliteDatabase;
let users: UserService;
let secrets: UserSecretService;
let app: FastifyInstance;
let ownerToken: string;
let guestToken: string;
function createApp() {
    const server = Fastify();
    registerMeetingRecordingRoutes(server, jwtSecret, users, secrets, sqlite, meetingProvider({ ...loadConfig(), openaiApiKey: "fixture", openaiModel: "meeting-fixture", openaiBaseUrl: "https://example.test/v1" }, users, {}));
    return server;
  }
const client = (token = ownerToken) => createMeetingRecordingApi(async (path, init) => {
    const headers = new Headers(init?.headers);
    if (token) headers.set("Authorization", `Bearer ${token}`);
    const method = init?.method as "GET" | "POST" | "PUT" | "PATCH" | "DELETE";
    const result = await app.inject({ method, url: path, headers: Object.fromEntries(headers), payload: init?.body as string | undefined });
    return new Response(result.rawPayload, { status: result.statusCode });
  });
const __jait_hook_2186 = async () => {
    const database = await openDatabase(":memory:");
    sqlite = database.sqlite;
    migrateDatabase(sqlite);
    users = new UserService(database.db);
    secrets = new UserSecretService(database.db, jwtSecret);
    const owner = users.createUser("meeting-owner", "fake-test-password");
    const guest = users.createUser("guest", "fake-test-password");
    ownerToken = await signAuthToken(owner, jwtSecret);
    guestToken = await signAuthToken(guest, jwtSecret);
    app = createApp();
  };
const __jait_hook_2712 = async () => {
    await app.close();
    sqlite.close();
    vi.unstubAllGlobals();
  };
await __jait_hook_2186();
try {
await (async()=>{

    await __jait_rejected(0, client("").settings());
    await __jait_rejected(1, client(guestToken).settings());
    await __jait_rejected(2, client(guestToken).latest());
    await __jait_rejected(3, client().saveSettings({ ...settings, parakeetUrl: "http://169.254.169.254:81/" }));
    __jait_thrown(4, () => meetingEndpoint("http://local.example:2000"));
    __jait_thrown(5, () => meetingEndpoint("http://user@127.0.0.1:2000"));
    const saved = await client().saveSettings(settings);
    __jait_capture(6, (saved));
    __jait_capture(7, (saved));
    const { obsidianToken: _obsidianToken, ...rest } = settings;
    __jait_capture(8, (await client().saveSettings(rest)));

})();

} finally {
await __jait_hook_2712();
}
}

break;
}
case "tailstatic_packages_gateway_src_routes_meeting_recordings_test_ts_75_3": {

const { default: Fastify } = await import((typeof Bun!=="undefined"?Bun.resolveSync("fastify", __jait_original_dir):__jait_require.resolve("fastify")));
const jwtSecret = "meeting-test-private-key";
const settings = { parakeetUrl: "http://127.0.0.1:18170",
  obsidianUrl: "http://127.0.0.1:18171", obsidianVault: "Test vault", obsidianToken: "test-token" };
/*__jait_scope_open__*/{
let sqlite: SqliteDatabase;
let users: UserService;
let secrets: UserSecretService;
let app: FastifyInstance;
let ownerToken: string;
let guestToken: string;
function createApp() {
    const server = Fastify();
    registerMeetingRecordingRoutes(server, jwtSecret, users, secrets, sqlite, meetingProvider({ ...loadConfig(), openaiApiKey: "fixture", openaiModel: "meeting-fixture", openaiBaseUrl: "https://example.test/v1" }, users, {}));
    return server;
  }
const client = (token = ownerToken) => createMeetingRecordingApi(async (path, init) => {
    const headers = new Headers(init?.headers);
    if (token) headers.set("Authorization", `Bearer ${token}`);
    const method = init?.method as "GET" | "POST" | "PUT" | "PATCH" | "DELETE";
    const result = await app.inject({ method, url: path, headers: Object.fromEntries(headers), payload: init?.body as string | undefined });
    return new Response(result.rawPayload, { status: result.statusCode });
  });
const __jait_hook_2186 = async () => {
    const database = await openDatabase(":memory:");
    sqlite = database.sqlite;
    migrateDatabase(sqlite);
    users = new UserService(database.db);
    secrets = new UserSecretService(database.db, jwtSecret);
    const owner = users.createUser("meeting-owner", "fake-test-password");
    const guest = users.createUser("guest", "fake-test-password");
    ownerToken = await signAuthToken(owner, jwtSecret);
    guestToken = await signAuthToken(guest, jwtSecret);
    app = createApp();
  };
const __jait_hook_2712 = async () => {
    await app.close();
    sqlite.close();
    vi.unstubAllGlobals();
  };
await __jait_hook_2186();
try {
await (async()=>{

    const api = client();
    await __jait_rejected(0, api.saveVoiceProfile("Jakob"));
    await api.saveSettings(settings);
    await __jait_rejected(1, client(guestToken).saveVoiceProfile("Jakob"));
    await __jait_rejected(2, api.saveVoiceProfile("Jakob:"));
    const result = await api.saveVoiceProfile("Jakob");
    __jait_capture(3, (result));
    __jait_capture(4, (result));
    const owner = users.findByUsername("meeting-owner")!;
    const configuration = readMeetingConfiguration(secrets, owner.id);
    const vector = Array.from({ length: 16 }, (_, index) => Number(index === 0));
    configuration.voiceProfile = [1, 2, 3].reduce((profile, byte) =>
      learnFromDictation(profile, { model: "a".repeat(64), vector }, Buffer.from([byte])), configuration.voiceProfile!);
    saveMeetingConfiguration(secrets, owner.id, configuration);
    __jait_capture(5, (await api.saveVoiceProfile(" Jakob ")));
    const external = vi.fn(async () => Response.json({ segments: [{ start: 0, text: "Ja.", ownerMatch: true }, { start: 5, text: "Nein." }] }));
    vi.stubGlobal("fetch", external);
    __jait_capture(6, (await api.preview("AQID", "audio/wav")));
    __jait_capture(7, (await api.preview("AQID", "audio/wav", true)));
    __jait_capture(8, (external.mock.calls));
    const endpoints = new MeetingEndpoints(configuration);
    const transcript = await endpoints.transcribe(Buffer.from([1, 2, 3]), "audio/wav");
    __jait_capture(9, (transcript));
    await api.saveVoiceProfile("");
    __jait_capture(10, (await api.settings()));
    __jait_captureType(11, (readMeetingConfiguration(secrets, owner.id).voiceProfile));
    __jait_capture(12, ((await api.preview("AQID", "audio/wav", true))[0]));

})();

} finally {
await __jait_hook_2712();
}
}

break;
}
case "tailstatic_packages_gateway_src_routes_meeting_recordings_test_ts_111_3": {

const { default: Fastify } = await import((typeof Bun!=="undefined"?Bun.resolveSync("fastify", __jait_original_dir):__jait_require.resolve("fastify")));
const jwtSecret = "meeting-test-private-key";
const settings = { parakeetUrl: "http://127.0.0.1:18170",
  obsidianUrl: "http://127.0.0.1:18171", obsidianVault: "Test vault", obsidianToken: "test-token" };
/*__jait_scope_open__*/{
let sqlite: SqliteDatabase;
let users: UserService;
let secrets: UserSecretService;
let app: FastifyInstance;
let ownerToken: string;
let guestToken: string;
function createApp() {
    const server = Fastify();
    registerMeetingRecordingRoutes(server, jwtSecret, users, secrets, sqlite, meetingProvider({ ...loadConfig(), openaiApiKey: "fixture", openaiModel: "meeting-fixture", openaiBaseUrl: "https://example.test/v1" }, users, {}));
    return server;
  }
const client = (token = ownerToken) => createMeetingRecordingApi(async (path, init) => {
    const headers = new Headers(init?.headers);
    if (token) headers.set("Authorization", `Bearer ${token}`);
    const method = init?.method as "GET" | "POST" | "PUT" | "PATCH" | "DELETE";
    const result = await app.inject({ method, url: path, headers: Object.fromEntries(headers), payload: init?.body as string | undefined });
    return new Response(result.rawPayload, { status: result.statusCode });
  });
const __jait_hook_2186 = async () => {
    const database = await openDatabase(":memory:");
    sqlite = database.sqlite;
    migrateDatabase(sqlite);
    users = new UserService(database.db);
    secrets = new UserSecretService(database.db, jwtSecret);
    const owner = users.createUser("meeting-owner", "fake-test-password");
    const guest = users.createUser("guest", "fake-test-password");
    ownerToken = await signAuthToken(owner, jwtSecret);
    guestToken = await signAuthToken(guest, jwtSecret);
    app = createApp();
  };
const __jait_hook_2712 = async () => {
    await app.close();
    sqlite.close();
    vi.unstubAllGlobals();
  };
await __jait_hook_2186();
try {
await (async()=>{

    const api = client();
    const input = {
      transcript: "[00:10:40] Speaker: Dann gibt es Situationen, wo wir Produkte von Microsoft nutzen.",
      question: "Was wurde zu Microsoft gesagt?",
      history: [
        { role: "user" as const, content: "Wer spricht gerade?" },
        { role: "assistant" as const, content: "Im Ausschnitt spricht ein unbenannter Speaker." },
      ],
    };
    await __jait_rejected(0, api.ask(input));
    await api.saveSettings(settings);
    await __jait_rejected(1, client(guestToken).ask(input));
    await __jait_rejected(2, api.ask({ ...input, transcript: "  " }));
    const external = vi.fn(async (url: string, init: RequestInit) => {
      __jait_capture(3, (String(url).endsWith("/chat/completions")));
      const body = JSON.parse(String(init.body));
      __jait_capture(4, (body));
      __jait_capture(5, (body.messages[0].content));
      __jait_capture(6, (body.messages[1].content));
      __jait_capture(7, (body.messages.slice(2, 4)), (input.history));
      __jait_capture(8, (body.messages.at(-1)), ({ role: "user", content: input.question }));
      return Response.json({ choices: [{ message: { content: "Genannt wurde, dass Microsoft-Produkte mit öffentlicher Adresse genutzt werden." } }] });
    });
    vi.stubGlobal("fetch", external);
    await __jait_captureResolved(9, (api.ask(input)));
    __jait_capture(10, (external.mock.calls));
    vi.stubGlobal("fetch", vi.fn(async () => new Response("nope", { status: 503 })));
    await __jait_rejected(11, api.ask(input));

})();

} finally {
await __jait_hook_2712();
}
}

break;
}
case "tailstatic_packages_gateway_src_routes_meeting_recordings_test_ts_142_3": {

const { default: Fastify } = await import((typeof Bun!=="undefined"?Bun.resolveSync("fastify", __jait_original_dir):__jait_require.resolve("fastify")));
const jwtSecret = "meeting-test-private-key";
const settings = { parakeetUrl: "http://127.0.0.1:18170",
  obsidianUrl: "http://127.0.0.1:18171", obsidianVault: "Test vault", obsidianToken: "test-token" };
/*__jait_scope_open__*/{
let sqlite: SqliteDatabase;
let users: UserService;
let secrets: UserSecretService;
let app: FastifyInstance;
let ownerToken: string;
let guestToken: string;
function createApp() {
    const server = Fastify();
    registerMeetingRecordingRoutes(server, jwtSecret, users, secrets, sqlite, meetingProvider({ ...loadConfig(), openaiApiKey: "fixture", openaiModel: "meeting-fixture", openaiBaseUrl: "https://example.test/v1" }, users, {}));
    return server;
  }
const client = (token = ownerToken) => createMeetingRecordingApi(async (path, init) => {
    const headers = new Headers(init?.headers);
    if (token) headers.set("Authorization", `Bearer ${token}`);
    const method = init?.method as "GET" | "POST" | "PUT" | "PATCH" | "DELETE";
    const result = await app.inject({ method, url: path, headers: Object.fromEntries(headers), payload: init?.body as string | undefined });
    return new Response(result.rawPayload, { status: result.statusCode });
  });
const __jait_hook_2186 = async () => {
    const database = await openDatabase(":memory:");
    sqlite = database.sqlite;
    migrateDatabase(sqlite);
    users = new UserService(database.db);
    secrets = new UserSecretService(database.db, jwtSecret);
    const owner = users.createUser("meeting-owner", "fake-test-password");
    const guest = users.createUser("guest", "fake-test-password");
    ownerToken = await signAuthToken(owner, jwtSecret);
    guestToken = await signAuthToken(guest, jwtSecret);
    app = createApp();
  };
const __jait_hook_2712 = async () => {
    await app.close();
    sqlite.close();
    vi.unstubAllGlobals();
  };
await __jait_hook_2186();
try {
await (async()=>{

    const api = client();
    await api.saveSettings(settings);
    vi.stubGlobal("fetch", vi.fn(async (url: string) => {
      __jait_capture(0, (String(url).endsWith("/chat/completions")));
      return Response.json({ choices: [{ message: { content: "## Summary\n\nShip Friday." } }] });
    }));
    const id = randomUUID();
    const attachmentId = randomUUID();
    const transcript = "[00:00:00] Maya: Ship Friday.";
    await api.create({ id, startedAt: "2026-11-27T08:15:30.000Z", totalBytes: 3, mimeType: "audio/wav" });
    await api.append(id, 0, "AQID");
    await api.submit(id, { complete: true, transcript });
    await vi.waitFor(async () => __jait_capture(1, (await api.latest()), ({ id, stage: "reviewing" })));
    const input = { id: attachmentId, name: "../screen.png", mimeType: "image/png", data: Buffer.from([1, 2, 3]).toString("base64") };
    await __jait_rejected(2, client(guestToken).addAttachments(id, [input]));
    await __jait_rejected(3, api.addAttachments(id, [{ ...input, mimeType: "text/plain" }]));
    await __jait_captureResolved(4, (api.addAttachments(id, [input])), ([
      { id: attachmentId, name: "screen.png", mimeType: "image/png", size: 3 },
    ]));
    const fetched = await app.inject({ method: "GET", url: `/api/meeting-recordings/notes/${id}/attachments/${attachmentId}`,
      headers: { authorization: `Bearer ${ownerToken}` } });
    __jait_capture(5, (fetched.statusCode));
    __jait_capture(6, (fetched.headers["content-type"]));
    __jait_capture(7, ([...new Uint8Array(await new Response(fetched.rawPayload).arrayBuffer())]));
    const guestFetch = await app.inject({ method: "GET", url: `/api/meeting-recordings/notes/${id}/attachments/${attachmentId}`,
      headers: { authorization: `Bearer ${guestToken}` } });
    __jait_capture(8, (guestFetch.statusCode));
    await __jait_captureResolved(9, (api.removeAttachment(id, attachmentId)));
    await __jait_captureResolved(10, (api.removeAttachment(id, attachmentId)));
    const missing = await app.inject({ method: "GET", url: `/api/meeting-recordings/notes/${id}/attachments/${attachmentId}`,
      headers: { authorization: `Bearer ${ownerToken}` } });
    __jait_capture(11, (missing.statusCode));
    await __jait_captureResolved(12, (api.addAttachments(id, [input])));
    await api.save(id, transcript);
    await vi.waitFor(async () => __jait_capture(13, (await api.latest()), ({ id, stage: "complete" })));
    const note = await api.note(id);
    __jait_capture(14, (note.markdown));
    __jait_capture(15, (note.markdown), (`![screen.png](attachments/${attachmentId})`));

})();

} finally {
await __jait_hook_2712();
}
}

break;
}
case "tailstatic_packages_gateway_src_routes_meeting_recordings_test_ts_183_3": {

const { default: Fastify } = await import((typeof Bun!=="undefined"?Bun.resolveSync("fastify", __jait_original_dir):__jait_require.resolve("fastify")));
const jwtSecret = "meeting-test-private-key";
const settings = { parakeetUrl: "http://127.0.0.1:18170",
  obsidianUrl: "http://127.0.0.1:18171", obsidianVault: "Test vault", obsidianToken: "test-token" };
/*__jait_scope_open__*/{
let sqlite: SqliteDatabase;
let users: UserService;
let secrets: UserSecretService;
let app: FastifyInstance;
let ownerToken: string;
let guestToken: string;
function createApp() {
    const server = Fastify();
    registerMeetingRecordingRoutes(server, jwtSecret, users, secrets, sqlite, meetingProvider({ ...loadConfig(), openaiApiKey: "fixture", openaiModel: "meeting-fixture", openaiBaseUrl: "https://example.test/v1" }, users, {}));
    return server;
  }
const client = (token = ownerToken) => createMeetingRecordingApi(async (path, init) => {
    const headers = new Headers(init?.headers);
    if (token) headers.set("Authorization", `Bearer ${token}`);
    const method = init?.method as "GET" | "POST" | "PUT" | "PATCH" | "DELETE";
    const result = await app.inject({ method, url: path, headers: Object.fromEntries(headers), payload: init?.body as string | undefined });
    return new Response(result.rawPayload, { status: result.statusCode });
  });
const __jait_hook_2186 = async () => {
    const database = await openDatabase(":memory:");
    sqlite = database.sqlite;
    migrateDatabase(sqlite);
    users = new UserService(database.db);
    secrets = new UserSecretService(database.db, jwtSecret);
    const owner = users.createUser("meeting-owner", "fake-test-password");
    const guest = users.createUser("guest", "fake-test-password");
    ownerToken = await signAuthToken(owner, jwtSecret);
    guestToken = await signAuthToken(guest, jwtSecret);
    app = createApp();
  };
const __jait_hook_2712 = async () => {
    await app.close();
    sqlite.close();
    vi.unstubAllGlobals();
  };
await __jait_hook_2186();
try {
await (async()=>{

    const api = client();
    const owner = users.findByUsername("meeting-owner")!;
    await api.saveSettings({ ...settings, dictationVoiceLabel: "Jakob" });
    await __jait_rejected(0, api.setMeetingVoiceCollection(true));
    const configuration = readMeetingConfiguration(secrets, owner.id);
    function vector(axis: number) {
      return Array.from({ length: 16 }, (_, index) => Number(index === axis));
    }
    const model = "a".repeat(64);
    let profile = configuration.voiceProfile!;
    for (const sample of ["one", "two", "three"]) {
      profile = learnFromDictation(profile, { model, vector: vector(0) }, Buffer.from(sample));
    }
    saveMeetingConfiguration(secrets, owner.id, { ...configuration, voiceProfile: profile });
    await __jait_captureResolved(1, (api.setMeetingVoiceCollection(true)));
    await __jait_rejected(2, client(guestToken).voiceProfiles());
    const pcm = Buffer.alloc(128_000).toString("base64");
    const guest = { model, vector: vector(1) };
    const self = { model, vector: vector(0) };
    const external = vi.fn(async (url: string, init: RequestInit) => {
      if (url.endsWith("/speaker-candidates")) {
        __jait_capture(3, (init.headers), ({ "x-jait-speaker-model": model }));
        __jait_capture(4, (init.body), (Buffer.from([1, 2, 3])));
        return Response.json([
          { embeddings: [self, self], pcm, start: 5 },
          { embeddings: [guest], pcm, start: 10 },
          { embeddings: [guest, self], pcm, start: 15 },
          { embeddings: [guest, guest], pcm, start: 20 },
          { embeddings: [guest, guest], pcm, start: 30 },
        ]);
      }
      if (url.endsWith("/chat/completions")) return Response.json({ choices: [{ message: { content: "Summary" } }] });
      return new Response(null, { status: 204 });
    });
    vi.stubGlobal("fetch", external);
    const startedAt = "2026-11-27T08:15:30.000Z";
    async function record() {
      const id = randomUUID();
      await api.create({ id, startedAt, totalBytes: 3, mimeType: "audio/wav" });
      await api.append(id, 0, "AQID");
      await api.submit(id, { complete: true, transcript: "Meeting", autoSave: true });
      await vi.waitFor(async () => __jait_capture(5, (await api.latest()), ({ id, stage: "complete" })));
      // Bun's SQLite returns null for a missing row; the Vitest shim returns undefined.
      __jait_captureType(6, (sqlite.prepare("SELECT audio FROM meeting_recording_chunks WHERE recording_id = ?").get(id) ?? undefined));
    }
    await record();
    const voices = await api.voiceProfiles();
    __jait_capture(7, (voices), ([startedAt]));
    const id = voices[0]!.id;
    const clip = await api.voiceSample(id);
    const wav = Buffer.from(await clip.arrayBuffer());
    __jait_capture(8, (wav.length));
    __jait_capture(9, (wav.subarray(0, 4).toString()));
    await __jait_rejected(10, client(guestToken).voiceSample(id));
    await api.nameVoice(id, "Maya");
    await __jait_rejected(11, api.voiceSample(id));
    await record();
    __jait_capture(12, (await api.voiceProfiles()), ([{ id, name: "Maya", recordedAt: startedAt, start: 20 }]));
    await api.deleteVoice(id);
    __jait_capture(13, (await api.voiceProfiles()));
    await api.setMeetingVoiceCollection(false);
    await record();
    __jait_capture(14, (await api.voiceProfiles()));
    __jait_capture(15, (external.mock.calls.filter(([url]) => url.endsWith("/speaker-candidates"))));

})();

} finally {
await __jait_hook_2712();
}
}

break;
}
case "tailstatic_packages_gateway_src_routes_meeting_recordings_test_ts_250_3": {

const { default: Fastify } = await import((typeof Bun!=="undefined"?Bun.resolveSync("fastify", __jait_original_dir):__jait_require.resolve("fastify")));
const jwtSecret = "meeting-test-private-key";
const settings = { parakeetUrl: "http://127.0.0.1:18170",
  obsidianUrl: "http://127.0.0.1:18171", obsidianVault: "Test vault", obsidianToken: "test-token" };
/*__jait_scope_open__*/{
let sqlite: SqliteDatabase;
let users: UserService;
let secrets: UserSecretService;
let app: FastifyInstance;
let ownerToken: string;
let guestToken: string;
function createApp() {
    const server = Fastify();
    registerMeetingRecordingRoutes(server, jwtSecret, users, secrets, sqlite, meetingProvider({ ...loadConfig(), openaiApiKey: "fixture", openaiModel: "meeting-fixture", openaiBaseUrl: "https://example.test/v1" }, users, {}));
    return server;
  }
const client = (token = ownerToken) => createMeetingRecordingApi(async (path, init) => {
    const headers = new Headers(init?.headers);
    if (token) headers.set("Authorization", `Bearer ${token}`);
    const method = init?.method as "GET" | "POST" | "PUT" | "PATCH" | "DELETE";
    const result = await app.inject({ method, url: path, headers: Object.fromEntries(headers), payload: init?.body as string | undefined });
    return new Response(result.rawPayload, { status: result.statusCode });
  });
const __jait_hook_2186 = async () => {
    const database = await openDatabase(":memory:");
    sqlite = database.sqlite;
    migrateDatabase(sqlite);
    users = new UserService(database.db);
    secrets = new UserSecretService(database.db, jwtSecret);
    const owner = users.createUser("meeting-owner", "fake-test-password");
    const guest = users.createUser("guest", "fake-test-password");
    ownerToken = await signAuthToken(owner, jwtSecret);
    guestToken = await signAuthToken(guest, jwtSecret);
    app = createApp();
  };
const __jait_hook_2712 = async () => {
    await app.close();
    sqlite.close();
    vi.unstubAllGlobals();
  };
await __jait_hook_2186();
try {
await (async()=>{

    const external = vi.fn(async (url: string, init: RequestInit) => {
      __jait_capture(0, (init.redirect));
      if (url.endsWith("/transcribe")) return Response.json({ segments: [{ start: 81.8, text: "Ship on Friday." }] });
      if (url.endsWith("/chat/completions")) return Response.json({ choices: [{ message: { content: "## Decisions\n\nShip on Friday." } }] });
      throw new Error(`Unexpected outbound request: ${url}`);
    });
    vi.stubGlobal("fetch", external);
    const api = client();
    const { parakeetUrl } = settings;
    __jait_capture(1, (await api.saveSettings({ parakeetUrl })));
    const id = randomUUID();
    const create = { id, startedAt: "2026-11-27T08:15:30.000Z", totalBytes: 3, mimeType: "audio/webm;codecs=opus" };
    __jait_capture(2, ((await api.create(create)).stage));
    await __jait_rejected(3, api.create({ ...create, id: randomUUID() }));
    await __jait_rejected(4, api.append(id, 1, "AQID"));
    await __jait_rejected(5, api.submit(id));
    await api.append(id, 0, "AQID");
    await app.close();
    app = createApp();
    __jait_capture(6, ((await api.create(create)).uploadedBytes));
    __jait_capture(7, ((await api.append(id, 0, "AQID")).uploadedBytes));
    sqlite.exec("CREATE TRIGGER reject_meeting_note BEFORE INSERT ON meeting_notes BEGIN SELECT RAISE(ABORT, 'fixture write failure'); END");
    await api.submit(id);
    await vi.waitFor(async () => __jait_capture(8, (await api.latest())));
    __jait_capture(9, (await api.notes()));
    sqlite.exec("DROP TRIGGER reject_meeting_note");
    await app.close();
    app = createApp();
    await api.retry(id);
    await vi.waitFor(async () => __jait_capture(10, ((await api.latest())?.stage)));
    __jait_capture(11, (external.mock.calls.filter(([url]) => url.endsWith("/transcribe"))));
    __jait_capture(12, (external.mock.calls.filter(([url]) => url.endsWith("/chat/completions"))));
    __jait_capture(13, (external.mock.calls));
    const path = `Meetings/2026/11/2026-11-27 Meeting ${id}.md`;
    __jait_capture(14, (await api.latest()), ({ notePath: path, noteUrl: `/memory?meeting=${id}` }));
    __jait_capture(15, (await api.notes()), ([{ id, path, startedAt: create.startedAt }]));
    const note = await api.note(id);
    __jait_capture(16, (note.markdown));
    __jait_capture(17, (note.markdown));
    await __jait_rejected(18, client(guestToken).notes());
    await __jait_rejected(19, client(guestToken).note(id));
    await __jait_rejected(20, client(guestToken).updateNote(id, "# Private", note.revision));
    __jait_capture(21, (await api.updateNote(id, "# Edited", note.revision)));
    await __jait_rejected(22, api.updateNote(id, "# Stale", note.revision));
    __jait_capture(23, (await api.note(id)));
    __jait_capture(24, (sqlite.prepare("SELECT transcript, summary FROM meeting_recordings WHERE id = ?").get(id)));
    sqlite.prepare("DELETE FROM meeting_recordings WHERE id = ?").run(id);
    __jait_capture(25, (await api.note(id)));
    await __jait_rejected(26, api.create(create));

})();

} finally {
await __jait_hook_2712();
}
}

break;
}
case "tailstatic_packages_gateway_src_routes_meeting_recordings_test_ts_302_3_each0": {

const { default: Fastify } = await import((typeof Bun!=="undefined"?Bun.resolveSync("fastify", __jait_original_dir):__jait_require.resolve("fastify")));
const jwtSecret = "meeting-test-private-key";
const settings = { parakeetUrl: "http://127.0.0.1:18170",
  obsidianUrl: "http://127.0.0.1:18171", obsidianVault: "Test vault", obsidianToken: "test-token" };
/*__jait_scope_open__*/{
let sqlite: SqliteDatabase;
let users: UserService;
let secrets: UserSecretService;
let app: FastifyInstance;
let ownerToken: string;
let guestToken: string;
function createApp() {
    const server = Fastify();
    registerMeetingRecordingRoutes(server, jwtSecret, users, secrets, sqlite, meetingProvider({ ...loadConfig(), openaiApiKey: "fixture", openaiModel: "meeting-fixture", openaiBaseUrl: "https://example.test/v1" }, users, {}));
    return server;
  }
const client = (token = ownerToken) => createMeetingRecordingApi(async (path, init) => {
    const headers = new Headers(init?.headers);
    if (token) headers.set("Authorization", `Bearer ${token}`);
    const method = init?.method as "GET" | "POST" | "PUT" | "PATCH" | "DELETE";
    const result = await app.inject({ method, url: path, headers: Object.fromEntries(headers), payload: init?.body as string | undefined });
    return new Response(result.rawPayload, { status: result.statusCode });
  });
const __jait_hook_2186 = async () => {
    const database = await openDatabase(":memory:");
    sqlite = database.sqlite;
    migrateDatabase(sqlite);
    users = new UserService(database.db);
    secrets = new UserSecretService(database.db, jwtSecret);
    const owner = users.createUser("meeting-owner", "fake-test-password");
    const guest = users.createUser("guest", "fake-test-password");
    ownerToken = await signAuthToken(owner, jwtSecret);
    guestToken = await signAuthToken(guest, jwtSecret);
    app = createApp();
  };
const __jait_hook_2712 = async () => {
    await app.close();
    sqlite.close();
    vi.unstubAllGlobals();
  };
/*__jait_scope_open__*/{
const complete = true;
await __jait_hook_2186();
try {
await (async()=>{

    const external = vi.fn(async (url: string, init: RequestInit) => {
      if (url.endsWith("/transcribe")) {
        return Response.json({ segments: [{ start: 4.8, text: "Send the manual tomorrow." }] });
      }
      if (url.endsWith("/chat/completions")) {
        __jait_capture(0, (init.body));
        return Response.json({ choices: [{ message: { content: "## Action items\n\nMaya will send the manual on Thursday." } }] });
      }
      return new Response(null, { status: 204 });
    });
    vi.stubGlobal("fetch", external);
    const api = client();
    await api.saveSettings(settings);
    await __jait_rejected(1, client(guestToken).preview("AQID", "audio/wav"));
    await __jait_rejected(2, api.preview("AQID", "audio/mp4"));
    __jait_capture(3, (await api.preview("AQID", "audio/wav")));
    const id = randomUUID();
    const transcript = "[00:00:04] Maya: I’ll send the revised manual on Thursday.";
    await api.create({ id, startedAt: "2026-11-27T08:15:30.000Z", totalBytes: 3, mimeType: "audio/aac" });
    await api.append(id, 0, "AQID");
    await __jait_rejected(4, api.save(id, transcript));
    await api.submit(id, { complete, transcript });
    await vi.waitFor(async () => __jait_capture(5, ((await api.latest())?.stage)));
    const expected = complete ? transcript : `[00:00:04] Send the manual tomorrow.\n\nLive edits and speaker assignments\n${transcript}`;
    __jait_capture(6, ((await api.latest())?.transcript), (expected));
    __jait_capture(7, (external.mock.calls), (complete ? 1 : 2));
    await app.close();
    app = createApp();
    __jait_capture(8, ((await api.latest())?.transcript), (expected));
    await api.save(id, transcript);
    await vi.waitFor(async () => __jait_capture(9, ((await api.latest())?.stage)));
    __jait_capture(10, ((await api.note(id)).markdown), (transcript));
    __jait_captureType(11, ((await api.latest())?.transcript));

})();

} finally {
await __jait_hook_2712();
}
}
}

break;
}
case "tailstatic_packages_gateway_src_routes_meeting_recordings_test_ts_302_3_each1": {

const { default: Fastify } = await import((typeof Bun!=="undefined"?Bun.resolveSync("fastify", __jait_original_dir):__jait_require.resolve("fastify")));
const jwtSecret = "meeting-test-private-key";
const settings = { parakeetUrl: "http://127.0.0.1:18170",
  obsidianUrl: "http://127.0.0.1:18171", obsidianVault: "Test vault", obsidianToken: "test-token" };
/*__jait_scope_open__*/{
let sqlite: SqliteDatabase;
let users: UserService;
let secrets: UserSecretService;
let app: FastifyInstance;
let ownerToken: string;
let guestToken: string;
function createApp() {
    const server = Fastify();
    registerMeetingRecordingRoutes(server, jwtSecret, users, secrets, sqlite, meetingProvider({ ...loadConfig(), openaiApiKey: "fixture", openaiModel: "meeting-fixture", openaiBaseUrl: "https://example.test/v1" }, users, {}));
    return server;
  }
const client = (token = ownerToken) => createMeetingRecordingApi(async (path, init) => {
    const headers = new Headers(init?.headers);
    if (token) headers.set("Authorization", `Bearer ${token}`);
    const method = init?.method as "GET" | "POST" | "PUT" | "PATCH" | "DELETE";
    const result = await app.inject({ method, url: path, headers: Object.fromEntries(headers), payload: init?.body as string | undefined });
    return new Response(result.rawPayload, { status: result.statusCode });
  });
const __jait_hook_2186 = async () => {
    const database = await openDatabase(":memory:");
    sqlite = database.sqlite;
    migrateDatabase(sqlite);
    users = new UserService(database.db);
    secrets = new UserSecretService(database.db, jwtSecret);
    const owner = users.createUser("meeting-owner", "fake-test-password");
    const guest = users.createUser("guest", "fake-test-password");
    ownerToken = await signAuthToken(owner, jwtSecret);
    guestToken = await signAuthToken(guest, jwtSecret);
    app = createApp();
  };
const __jait_hook_2712 = async () => {
    await app.close();
    sqlite.close();
    vi.unstubAllGlobals();
  };
/*__jait_scope_open__*/{
const complete = false;
await __jait_hook_2186();
try {
await (async()=>{

    const external = vi.fn(async (url: string, init: RequestInit) => {
      if (url.endsWith("/transcribe")) {
        return Response.json({ segments: [{ start: 4.8, text: "Send the manual tomorrow." }] });
      }
      if (url.endsWith("/chat/completions")) {
        __jait_capture(0, (init.body));
        return Response.json({ choices: [{ message: { content: "## Action items\n\nMaya will send the manual on Thursday." } }] });
      }
      return new Response(null, { status: 204 });
    });
    vi.stubGlobal("fetch", external);
    const api = client();
    await api.saveSettings(settings);
    await __jait_rejected(1, client(guestToken).preview("AQID", "audio/wav"));
    await __jait_rejected(2, api.preview("AQID", "audio/mp4"));
    __jait_capture(3, (await api.preview("AQID", "audio/wav")));
    const id = randomUUID();
    const transcript = "[00:00:04] Maya: I’ll send the revised manual on Thursday.";
    await api.create({ id, startedAt: "2026-11-27T08:15:30.000Z", totalBytes: 3, mimeType: "audio/aac" });
    await api.append(id, 0, "AQID");
    await __jait_rejected(4, api.save(id, transcript));
    await api.submit(id, { complete, transcript });
    await vi.waitFor(async () => __jait_capture(5, ((await api.latest())?.stage)));
    const expected = complete ? transcript : `[00:00:04] Send the manual tomorrow.\n\nLive edits and speaker assignments\n${transcript}`;
    __jait_capture(6, ((await api.latest())?.transcript), (expected));
    __jait_capture(7, (external.mock.calls), (complete ? 1 : 2));
    await app.close();
    app = createApp();
    __jait_capture(8, ((await api.latest())?.transcript), (expected));
    await api.save(id, transcript);
    await vi.waitFor(async () => __jait_capture(9, ((await api.latest())?.stage)));
    __jait_capture(10, ((await api.note(id)).markdown), (transcript));
    __jait_captureType(11, ((await api.latest())?.transcript));

})();

} finally {
await __jait_hook_2712();
}
}
}

break;
}
case "tailstatic_packages_gateway_src_routes_meeting_recordings_test_ts_338_3_each0": {

const { default: Fastify } = await import((typeof Bun!=="undefined"?Bun.resolveSync("fastify", __jait_original_dir):__jait_require.resolve("fastify")));
const jwtSecret = "meeting-test-private-key";
const settings = { parakeetUrl: "http://127.0.0.1:18170",
  obsidianUrl: "http://127.0.0.1:18171", obsidianVault: "Test vault", obsidianToken: "test-token" };
/*__jait_scope_open__*/{
let sqlite: SqliteDatabase;
let users: UserService;
let secrets: UserSecretService;
let app: FastifyInstance;
let ownerToken: string;
let guestToken: string;
function createApp() {
    const server = Fastify();
    registerMeetingRecordingRoutes(server, jwtSecret, users, secrets, sqlite, meetingProvider({ ...loadConfig(), openaiApiKey: "fixture", openaiModel: "meeting-fixture", openaiBaseUrl: "https://example.test/v1" }, users, {}));
    return server;
  }
const client = (token = ownerToken) => createMeetingRecordingApi(async (path, init) => {
    const headers = new Headers(init?.headers);
    if (token) headers.set("Authorization", `Bearer ${token}`);
    const method = init?.method as "GET" | "POST" | "PUT" | "PATCH" | "DELETE";
    const result = await app.inject({ method, url: path, headers: Object.fromEntries(headers), payload: init?.body as string | undefined });
    return new Response(result.rawPayload, { status: result.statusCode });
  });
const __jait_hook_2186 = async () => {
    const database = await openDatabase(":memory:");
    sqlite = database.sqlite;
    migrateDatabase(sqlite);
    users = new UserService(database.db);
    secrets = new UserSecretService(database.db, jwtSecret);
    const owner = users.createUser("meeting-owner", "fake-test-password");
    const guest = users.createUser("guest", "fake-test-password");
    ownerToken = await signAuthToken(owner, jwtSecret);
    guestToken = await signAuthToken(guest, jwtSecret);
    app = createApp();
  };
const __jait_hook_2712 = async () => {
    await app.close();
    sqlite.close();
    vi.unstubAllGlobals();
  };
/*__jait_scope_open__*/{
const complete = true;
await __jait_hook_2186();
try {
await (async()=>{

    const external = vi.fn(async (url: string, init: RequestInit) => {
      if (url.endsWith("/transcribe")) {
        if (external.mock.calls.filter(([called]) => called.endsWith("/transcribe")).length === 1) {
          return new Response(null, { status: 503 });
        }
        return Response.json({ segments: [{ start: 2, text: "Recovered speech." }] });
      }
      if (url.endsWith("/chat/completions")) {
        __jait_capture(0, (init.body));
        return Response.json({ choices: [{ message: { content: "## Summary\n\nMaya offered to take the minutes." } }] });
      }
      return new Response(null, { status: 204 });
    });
    vi.stubGlobal("fetch", external);
    const api = client();
    await api.saveSettings(settings);
    const id = randomUUID();
    const transcript = "[00:00:01] Maya: Take the minutes.";
    await api.create({ id, startedAt: "2026-11-27T08:15:30.000Z", totalBytes: 3, mimeType: "audio/aac" });
    await api.append(id, 0, "AQID");
    await api.submit(id, { complete, transcript, autoSave: true });
    if (!complete) {
      await vi.waitFor(async () => __jait_capture(1, ((await api.latest())?.stage)));
      await app.close();
      app = createApp();
      await api.retry(id);
    }
    await vi.waitFor(async () => __jait_capture(2, ((await api.latest())?.stage)));
    __jait_capture(3, (external.mock.calls.filter(([url]) => url.endsWith("/transcribe"))), (complete ? 0 : 2));
    const note = await api.note(id);
    __jait_capture(4, (note.markdown), (transcript));
    if (!complete) __jait_capture(5, (note.markdown));
    __jait_capture(6, (note.path), (`Meetings/2026/11/2026-11-27 Meeting ${id}.md`));

})();

} finally {
await __jait_hook_2712();
}
}
}

break;
}
case "tailstatic_packages_gateway_src_routes_meeting_recordings_test_ts_338_3_each1": {

const { default: Fastify } = await import((typeof Bun!=="undefined"?Bun.resolveSync("fastify", __jait_original_dir):__jait_require.resolve("fastify")));
const jwtSecret = "meeting-test-private-key";
const settings = { parakeetUrl: "http://127.0.0.1:18170",
  obsidianUrl: "http://127.0.0.1:18171", obsidianVault: "Test vault", obsidianToken: "test-token" };
/*__jait_scope_open__*/{
let sqlite: SqliteDatabase;
let users: UserService;
let secrets: UserSecretService;
let app: FastifyInstance;
let ownerToken: string;
let guestToken: string;
function createApp() {
    const server = Fastify();
    registerMeetingRecordingRoutes(server, jwtSecret, users, secrets, sqlite, meetingProvider({ ...loadConfig(), openaiApiKey: "fixture", openaiModel: "meeting-fixture", openaiBaseUrl: "https://example.test/v1" }, users, {}));
    return server;
  }
const client = (token = ownerToken) => createMeetingRecordingApi(async (path, init) => {
    const headers = new Headers(init?.headers);
    if (token) headers.set("Authorization", `Bearer ${token}`);
    const method = init?.method as "GET" | "POST" | "PUT" | "PATCH" | "DELETE";
    const result = await app.inject({ method, url: path, headers: Object.fromEntries(headers), payload: init?.body as string | undefined });
    return new Response(result.rawPayload, { status: result.statusCode });
  });
const __jait_hook_2186 = async () => {
    const database = await openDatabase(":memory:");
    sqlite = database.sqlite;
    migrateDatabase(sqlite);
    users = new UserService(database.db);
    secrets = new UserSecretService(database.db, jwtSecret);
    const owner = users.createUser("meeting-owner", "fake-test-password");
    const guest = users.createUser("guest", "fake-test-password");
    ownerToken = await signAuthToken(owner, jwtSecret);
    guestToken = await signAuthToken(guest, jwtSecret);
    app = createApp();
  };
const __jait_hook_2712 = async () => {
    await app.close();
    sqlite.close();
    vi.unstubAllGlobals();
  };
/*__jait_scope_open__*/{
const complete = false;
await __jait_hook_2186();
try {
await (async()=>{

    const external = vi.fn(async (url: string, init: RequestInit) => {
      if (url.endsWith("/transcribe")) {
        if (external.mock.calls.filter(([called]) => called.endsWith("/transcribe")).length === 1) {
          return new Response(null, { status: 503 });
        }
        return Response.json({ segments: [{ start: 2, text: "Recovered speech." }] });
      }
      if (url.endsWith("/chat/completions")) {
        __jait_capture(0, (init.body));
        return Response.json({ choices: [{ message: { content: "## Summary\n\nMaya offered to take the minutes." } }] });
      }
      return new Response(null, { status: 204 });
    });
    vi.stubGlobal("fetch", external);
    const api = client();
    await api.saveSettings(settings);
    const id = randomUUID();
    const transcript = "[00:00:01] Maya: Take the minutes.";
    await api.create({ id, startedAt: "2026-11-27T08:15:30.000Z", totalBytes: 3, mimeType: "audio/aac" });
    await api.append(id, 0, "AQID");
    await api.submit(id, { complete, transcript, autoSave: true });
    if (!complete) {
      await vi.waitFor(async () => __jait_capture(1, ((await api.latest())?.stage)));
      await app.close();
      app = createApp();
      await api.retry(id);
    }
    await vi.waitFor(async () => __jait_capture(2, ((await api.latest())?.stage)));
    __jait_capture(3, (external.mock.calls.filter(([url]) => url.endsWith("/transcribe"))), (complete ? 0 : 2));
    const note = await api.note(id);
    __jait_capture(4, (note.markdown), (transcript));
    if (!complete) __jait_capture(5, (note.markdown));
    __jait_capture(6, (note.path), (`Meetings/2026/11/2026-11-27 Meeting ${id}.md`));

})();

} finally {
await __jait_hook_2712();
}
}
}

break;
}
default: throw new Error('unknown tailstatic fixture');
 }
 return __jait_observations;
}
