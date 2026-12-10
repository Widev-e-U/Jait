// Translated fixture from packages/gateway/src/routes/mcp-settings.test.ts; expected literals are in tail_static.rs.
import { randomUUID } from "node:crypto";

import type { AppConfig } from "../../../../packages/gateway/src/config.js";
import { migrateDatabase, openDatabase } from "../../../../packages/gateway/src/db/index.js";
import { readMeetingConfiguration, saveMeetingConfiguration } from "../../../../packages/gateway/src/meetings/configuration.js";
import { learnFromDictation } from "../../../../packages/gateway/src/meetings/voice-profile.js";
import { ProviderRegistry } from "../../../../packages/gateway/src/providers/registry.js";
import { ConsentAwareExecutor } from "../../../../packages/gateway/src/security/consent-executor.js";
import { ConsentManager } from "../../../../packages/gateway/src/security/consent-manager.js";
import { signAuthToken } from "../../../../packages/gateway/src/security/http-auth.js";
import { getProfile } from "../../../../packages/gateway/src/security/tool-profiles.js";
import { TrustEngine } from "../../../../packages/gateway/src/security/trust-engine.js";
import { SecretInputService } from "../../../../packages/gateway/src/services/secret-input.js";
import { SessionStateService } from "../../../../packages/gateway/src/services/session-state.js";
import { SessionService } from "../../../../packages/gateway/src/services/sessions.js";
import { UserSecretService } from "../../../../packages/gateway/src/services/user-secrets.js";
import { UserService } from "../../../../packages/gateway/src/services/users.js";
import { ToolRegistry } from "../../../../packages/gateway/src/tools/registry.js";
import type { SettingsIntegrations } from "../../../../packages/gateway/src/tools/settings-integrations.js";
import { createMeetingNoteTools } from "../../../../packages/gateway/src/tools/meeting-note-tools.js";
import { createSettingsTools } from "../../../../packages/gateway/src/tools/settings-tools.js";
import { registerMcpRoutes } from "../../../../packages/gateway/src/routes/mcp-server.js";
import { vi } from '../tailmock.ts';
import { createRequire as __jait_createRequire } from 'node:module';
import { observe as __jait_observe } from '../tailtransport.ts';
import { mkdir as __jait_mkdir } from 'node:fs/promises';
import { fileURLToPath as __jait_fileURLToPath } from 'node:url';
const __jait_original_url=new URL("../../../../packages/gateway/src/routes/mcp-settings.test.ts",import.meta.url).href;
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
case "tailstatic_packages_gateway_src_routes_mcp_settings_test_ts_86_3": {

const { default: Fastify } = await import((typeof Bun!=="undefined"?Bun.resolveSync("fastify", __jait_original_dir):__jait_require.resolve("fastify")));
const config = { host: "127.0.0.1", port: 3000, jwtSecret: "test-secret" } as AppConfig;
const projectRoot = process.cwd();
const cleanups: (() => unknown | Promise<unknown>)[] = [];
async function setup(integrations?: SettingsIntegrations) {
  const { db, sqlite } = await openDatabase(":memory:");
  cleanups.push(() => sqlite.close());
  migrateDatabase(sqlite);
  const userService = new UserService(db);
  const owner = userService.createUser("owner", "password123");
  const other = userService.createUser("other", "password123");
  const sessionService = new SessionService(db);
  const sessionState = new SessionStateService(db);
  const session = sessionService.create({ userId: owner.id, projectPath: projectRoot });
  const bearer = await signAuthToken({ id: owner.id, username: owner.username }, config.jwtSecret);
  const otherBearer = await signAuthToken({ id: other.id, username: other.username }, config.jwtSecret);
  const secrets = new SecretInputService();
  const meetingSecrets = new UserSecretService(db, config.jwtSecret);
  const registry = new ToolRegistry();
  for (const tool of createSettingsTools(userService, registry, secrets, { ...integrations, meetingSecrets })) registry.register(tool);
  for (const tool of createMeetingNoteTools(sqlite, userService)) registry.register(tool);
  const consent = new ConsentManager({ defaultTimeoutMs: 2000 });
  const executor = new ConsentAwareExecutor({
    toolRegistry: registry, consentManager: consent, trustEngine: new TrustEngine(),
    permissions: getProfile("coding"), sessionApprovals: new Set(),
  });
  const app = Fastify();
  cleanups.push(() => app.close());
  registerMcpRoutes(app, {
    config, toolRegistry: registry, userService, sessionService, sessionState,
    toolExecutor: (name, input, context) => executor.execute(name, input, context),
  });
  const [_, signed] = new ProviderRegistry().buildJaitMcpServerRefs(config, undefined, {
    userId: owner.id, sessionId: session.id, projectRoot, runtimeMode: "full-access",
  });
  const endpoint = signed!.url!;
  async function call(name: string, args = {}, headers: Record<string, string> = {}, url = endpoint) {
    return (await app.inject({
      method: "POST", url, headers,
      payload: { jsonrpc: "2.0", id: 1, method: "tools/call", params: { name, arguments: args } },
    })).json();
  }
  const list = async () => (await app.inject({
    method: "POST", url: endpoint, headers: signed!.headers!,
    payload: { jsonrpc: "2.0", id: 1, method: "tools/list" },
  })).json();
  return { sqlite, owner, other, userService, sessionService, session, sessionState, bearer, otherBearer, secrets, meetingSecrets, consent, call, list, signed: signed!.headers! };
}
async function pending(consent: ConsentManager) {
  return vi.waitFor(() => {
    const request = consent.listPending()[0];
    __jait_captureType(0, (request));
    return request!;
  });
}
const __jait_hook_1603 = async () => {
  for (const cleanup of cleanups.splice(0).reverse()) await cleanup();
};
/*__jait_scope_open__*/{

try {
await (async()=>{

    const { owner, other, userService, sessionService, session, sessionState, bearer, otherBearer, consent, call, signed } = await setup();
    __jait_capture(1, (await call("settings_get")));
    __jait_capture(2, (await call("settings_update", { theme: "dark" })));
    __jait_capture(3, (await call("settings_update", { theme: "dark" }, { authorization: `Bearer ${otherBearer}` })));
    __jait_capture(4, (consent.pendingCount));

    // A caller-supplied full-access URL is not the mode selected by the gateway.
    const auth = { authorization: `Bearer ${bearer}` };
    const denied = call("settings_update", { theme: "dark" }, auth);
    const request = await pending(consent);
    __jait_capture(5, (request.preview));
    __jait_capture(6, (userService.getSettings(owner.id).theme));
    consent.reject(request.id);
    __jait_capture(7, (await denied));

    const approved = call("settings_update", { theme: "dark" }, auth);
    consent.approve((await pending(consent)).id);
    __jait_capture(8, (await approved));
    __jait_capture(9, (userService.getSettings(owner.id).theme));
    __jait_capture(10, (userService.getSettings(other.id).theme));

    __jait_capture(11, (await call("settings_update", { theme: "light" }, signed)));
    __jait_capture(12, (consent.pendingCount));
    __jait_capture(13, (userService.getSettings(owner.id).theme));

    sessionState.set(session.id, { "chat.providerRuntimeMode": "supervised" });
    const oldGrant = call("settings_update", { theme: "system" }, signed);
    consent.reject((await pending(consent)).id);
    __jait_capture(14, (await oldGrant));

    // Switching a gateway-signed supervised session to Full access mid-turn
    // preserves the signed settings grant and honors the live Full access mode.
    const [, supervisedSigned] = new ProviderRegistry().buildJaitMcpServerRefs(config, undefined, {
      userId: owner.id, sessionId: session.id, projectRoot, runtimeMode: "supervised",
    });
    sessionState.set(session.id, { "chat.providerRuntimeMode": "full-access" });
    __jait_capture(15, (await call("settings_update", { theme: "dark" }, supervisedSigned!.headers!, supervisedSigned!.url!)));
    __jait_capture(16, (consent.pendingCount));
    __jait_capture(17, (userService.getSettings(owner.id).theme));
  
})();

} finally {
await __jait_hook_1603();
}
}

break;
}
case "tailstatic_packages_gateway_src_routes_mcp_settings_test_ts_129_3": {

const { default: Fastify } = await import((typeof Bun!=="undefined"?Bun.resolveSync("fastify", __jait_original_dir):__jait_require.resolve("fastify")));
const config = { host: "127.0.0.1", port: 3000, jwtSecret: "test-secret" } as AppConfig;
const projectRoot = process.cwd();
const cleanups: (() => unknown | Promise<unknown>)[] = [];
async function setup(integrations?: SettingsIntegrations) {
  const { db, sqlite } = await openDatabase(":memory:");
  cleanups.push(() => sqlite.close());
  migrateDatabase(sqlite);
  const userService = new UserService(db);
  const owner = userService.createUser("owner", "password123");
  const other = userService.createUser("other", "password123");
  const sessionService = new SessionService(db);
  const sessionState = new SessionStateService(db);
  const session = sessionService.create({ userId: owner.id, projectPath: projectRoot });
  const bearer = await signAuthToken({ id: owner.id, username: owner.username }, config.jwtSecret);
  const otherBearer = await signAuthToken({ id: other.id, username: other.username }, config.jwtSecret);
  const secrets = new SecretInputService();
  const meetingSecrets = new UserSecretService(db, config.jwtSecret);
  const registry = new ToolRegistry();
  for (const tool of createSettingsTools(userService, registry, secrets, { ...integrations, meetingSecrets })) registry.register(tool);
  for (const tool of createMeetingNoteTools(sqlite, userService)) registry.register(tool);
  const consent = new ConsentManager({ defaultTimeoutMs: 2000 });
  const executor = new ConsentAwareExecutor({
    toolRegistry: registry, consentManager: consent, trustEngine: new TrustEngine(),
    permissions: getProfile("coding"), sessionApprovals: new Set(),
  });
  const app = Fastify();
  cleanups.push(() => app.close());
  registerMcpRoutes(app, {
    config, toolRegistry: registry, userService, sessionService, sessionState,
    toolExecutor: (name, input, context) => executor.execute(name, input, context),
  });
  const [_, signed] = new ProviderRegistry().buildJaitMcpServerRefs(config, undefined, {
    userId: owner.id, sessionId: session.id, projectRoot, runtimeMode: "full-access",
  });
  const endpoint = signed!.url!;
  async function call(name: string, args = {}, headers: Record<string, string> = {}, url = endpoint) {
    return (await app.inject({
      method: "POST", url, headers,
      payload: { jsonrpc: "2.0", id: 1, method: "tools/call", params: { name, arguments: args } },
    })).json();
  }
  const list = async () => (await app.inject({
    method: "POST", url: endpoint, headers: signed!.headers!,
    payload: { jsonrpc: "2.0", id: 1, method: "tools/list" },
  })).json();
  return { sqlite, owner, other, userService, sessionService, session, sessionState, bearer, otherBearer, secrets, meetingSecrets, consent, call, list, signed: signed!.headers! };
}
async function pending(consent: ConsentManager) {
  return vi.waitFor(() => {
    const request = consent.listPending()[0];
    __jait_captureType(0, (request));
    return request!;
  });
}
const __jait_hook_1603 = async () => {
  for (const cleanup of cleanups.splice(0).reverse()) await cleanup();
};
/*__jait_scope_open__*/{

try {
await (async()=>{

    const { owner, userService, secrets, call, signed } = await setup();
    userService.updateSettings(owner.id, { apiKeys: { OPENAI_API_KEY: "fixture-existing-key", OLD_OPTION: "preserved" } });
    __jait_capture(1, (await call("settings_update", { theme: "dark", config: { OPENAI_API_KEY: "inline-key" } }, signed)));
    __jait_capture(2, (userService.getSettings(owner.id).theme));
    __jait_capture(3, (await call("settings_update", { theme: "dark", config: { OPENAI_REALTIME_VOICE: "sage" }, backendInstances: [
      { id: "local", type: "ollama", name: "Local", baseUrl: "localhost:11434", model: "local-model" },
    ] }, signed)));
    __jait_capture(4, (userService.getSettings(owner.id)));

    const entering = call("settings_update", { backendCredential: "local" }, signed);
    const secretPrompt = await vi.waitFor(() => {
      const prompt = secrets.listPending()[0];
      __jait_captureType(5, (prompt));
      return prompt!;
    });
    secrets.submit(secretPrompt.id, "fixture-private-backend-key", owner.id);
    const updated = await entering;
    __jait_capture(6, (updated));
    __jait_capture(7, (JSON.stringify(updated)));
    const snapshot = JSON.stringify(await call("settings_get", {}, signed));
    __jait_capture(8, (snapshot));
    __jait_capture(9, (snapshot));
    __jait_capture(10, (snapshot));
    __jait_capture(11, (snapshot));
  
})();

} finally {
await __jait_hook_1603();
}
}

break;
}
case "tailstatic_packages_gateway_src_routes_mcp_settings_test_ts_155_3": {

const { default: Fastify } = await import((typeof Bun!=="undefined"?Bun.resolveSync("fastify", __jait_original_dir):__jait_require.resolve("fastify")));
const config = { host: "127.0.0.1", port: 3000, jwtSecret: "test-secret" } as AppConfig;
const projectRoot = process.cwd();
const cleanups: (() => unknown | Promise<unknown>)[] = [];
async function setup(integrations?: SettingsIntegrations) {
  const { db, sqlite } = await openDatabase(":memory:");
  cleanups.push(() => sqlite.close());
  migrateDatabase(sqlite);
  const userService = new UserService(db);
  const owner = userService.createUser("owner", "password123");
  const other = userService.createUser("other", "password123");
  const sessionService = new SessionService(db);
  const sessionState = new SessionStateService(db);
  const session = sessionService.create({ userId: owner.id, projectPath: projectRoot });
  const bearer = await signAuthToken({ id: owner.id, username: owner.username }, config.jwtSecret);
  const otherBearer = await signAuthToken({ id: other.id, username: other.username }, config.jwtSecret);
  const secrets = new SecretInputService();
  const meetingSecrets = new UserSecretService(db, config.jwtSecret);
  const registry = new ToolRegistry();
  for (const tool of createSettingsTools(userService, registry, secrets, { ...integrations, meetingSecrets })) registry.register(tool);
  for (const tool of createMeetingNoteTools(sqlite, userService)) registry.register(tool);
  const consent = new ConsentManager({ defaultTimeoutMs: 2000 });
  const executor = new ConsentAwareExecutor({
    toolRegistry: registry, consentManager: consent, trustEngine: new TrustEngine(),
    permissions: getProfile("coding"), sessionApprovals: new Set(),
  });
  const app = Fastify();
  cleanups.push(() => app.close());
  registerMcpRoutes(app, {
    config, toolRegistry: registry, userService, sessionService, sessionState,
    toolExecutor: (name, input, context) => executor.execute(name, input, context),
  });
  const [_, signed] = new ProviderRegistry().buildJaitMcpServerRefs(config, undefined, {
    userId: owner.id, sessionId: session.id, projectRoot, runtimeMode: "full-access",
  });
  const endpoint = signed!.url!;
  async function call(name: string, args = {}, headers: Record<string, string> = {}, url = endpoint) {
    return (await app.inject({
      method: "POST", url, headers,
      payload: { jsonrpc: "2.0", id: 1, method: "tools/call", params: { name, arguments: args } },
    })).json();
  }
  const list = async () => (await app.inject({
    method: "POST", url: endpoint, headers: signed!.headers!,
    payload: { jsonrpc: "2.0", id: 1, method: "tools/list" },
  })).json();
  return { sqlite, owner, other, userService, sessionService, session, sessionState, bearer, otherBearer, secrets, meetingSecrets, consent, call, list, signed: signed!.headers! };
}
async function pending(consent: ConsentManager) {
  return vi.waitFor(() => {
    const request = consent.listPending()[0];
    __jait_captureType(0, (request));
    return request!;
  });
}
const __jait_hook_1603 = async () => {
  for (const cleanup of cleanups.splice(0).reverse()) await cleanup();
};
/*__jait_scope_open__*/{

try {
await (async()=>{

    const { owner, other, sessionService, secrets, meetingSecrets, call, list, signed } = await setup();
    const { result: { tools } } = await list();
    __jait_capture(1, (tools.find(({ name }: { name: string }) => name === "settings_update").inputSchema.properties.meetingRecording.properties.learnMeetingVoices));
    const update = (meetingRecording: Record<string, unknown>) => call("settings_update", { meetingRecording }, signed);
    __jait_capture(2, (await update({ learnMeetingVoices: true })));
    __jait_capture(3, (await update({ parakeetUrl: "http://169.254.169.254:8080" })));
    __jait_capture(4, (await update({ obsidianToken: "fixture-inline-secret" })));
    __jait_capture(5, (await update({ parakeetUrl: "http://127.0.0.1:8000", obsidianUrl: "http://127.0.0.1:27124", dictationVoiceLabel: "Owner" })));
    const configBefore = readMeetingConfiguration(meetingSecrets, owner.id);
    const model = "a".repeat(64);
    const vector = Array.from({ length: 16 }, (_, index) => Number(index === 0));
    const voiceProfile = [1, 2, 3].reduce((profile, byte) =>
      learnFromDictation(profile, { model, vector }, Buffer.from([byte])), configBefore.voiceProfile!);
    saveMeetingConfiguration(meetingSecrets, owner.id, { ...configBefore, voiceProfile });

    const enabled = await update({ learnMeetingVoices: true });
    __jait_capture(6, (enabled));
    __jait_capture(7, (JSON.stringify(enabled)));
    __jait_capture(8, (await update({ learnMeetingVoices: false, dictationVoiceLabel: "Updated owner" })));
    __jait_capture(9, (readMeetingConfiguration(meetingSecrets, owner.id)));
    const otherSession = sessionService.create({ userId: other.id, projectPath: projectRoot });
    const [, otherGrant] = new ProviderRegistry().buildJaitMcpServerRefs(config, undefined, {
      userId: other.id, sessionId: otherSession.id, projectRoot, runtimeMode: "full-access",
    });
    __jait_capture(10, (await call("settings_update", { meetingRecording: { learnMeetingVoices: false } }, otherGrant!.headers, otherGrant!.url)));
    const otherSnapshot = await call("settings_get", {}, otherGrant!.headers, otherGrant!.url);
    __jait_capture(11, (otherSnapshot));
    __jait_capture(12, (JSON.stringify(otherSnapshot)));

    const entering = update({ obsidianCredential: "prompt" });
    const prompt = await vi.waitFor(() => {
      __jait_captureType(13, (secrets.listPending()[0]));
      return secrets.listPending()[0]!;
    });
    secrets.submit(prompt.id, "fixture-private-obsidian-token", owner.id);
    const saved = await entering;
    __jait_capture(14, (saved));
    __jait_capture(15, (JSON.stringify(saved)));
    __jait_capture(16, (await update({ obsidianUrl: "http://127.0.0.1:27125" })));
    const snapshot = JSON.stringify(await call("settings_get", {}, signed));
    __jait_capture(17, (snapshot));
    __jait_capture(18, (snapshot));
    __jait_capture(19, (snapshot), (model));
    __jait_capture(20, (await update({ obsidianCredential: "clear" })));
    __jait_capture(21, (readMeetingConfiguration(meetingSecrets, owner.id).obsidianToken));
  
})();

} finally {
await __jait_hook_1603();
}
}

break;
}
case "tailstatic_packages_gateway_src_routes_mcp_settings_test_ts_208_3": {

const { default: Fastify } = await import((typeof Bun!=="undefined"?Bun.resolveSync("fastify", __jait_original_dir):__jait_require.resolve("fastify")));
const config = { host: "127.0.0.1", port: 3000, jwtSecret: "test-secret" } as AppConfig;
const projectRoot = process.cwd();
const cleanups: (() => unknown | Promise<unknown>)[] = [];
async function setup(integrations?: SettingsIntegrations) {
  const { db, sqlite } = await openDatabase(":memory:");
  cleanups.push(() => sqlite.close());
  migrateDatabase(sqlite);
  const userService = new UserService(db);
  const owner = userService.createUser("owner", "password123");
  const other = userService.createUser("other", "password123");
  const sessionService = new SessionService(db);
  const sessionState = new SessionStateService(db);
  const session = sessionService.create({ userId: owner.id, projectPath: projectRoot });
  const bearer = await signAuthToken({ id: owner.id, username: owner.username }, config.jwtSecret);
  const otherBearer = await signAuthToken({ id: other.id, username: other.username }, config.jwtSecret);
  const secrets = new SecretInputService();
  const meetingSecrets = new UserSecretService(db, config.jwtSecret);
  const registry = new ToolRegistry();
  for (const tool of createSettingsTools(userService, registry, secrets, { ...integrations, meetingSecrets })) registry.register(tool);
  for (const tool of createMeetingNoteTools(sqlite, userService)) registry.register(tool);
  const consent = new ConsentManager({ defaultTimeoutMs: 2000 });
  const executor = new ConsentAwareExecutor({
    toolRegistry: registry, consentManager: consent, trustEngine: new TrustEngine(),
    permissions: getProfile("coding"), sessionApprovals: new Set(),
  });
  const app = Fastify();
  cleanups.push(() => app.close());
  registerMcpRoutes(app, {
    config, toolRegistry: registry, userService, sessionService, sessionState,
    toolExecutor: (name, input, context) => executor.execute(name, input, context),
  });
  const [_, signed] = new ProviderRegistry().buildJaitMcpServerRefs(config, undefined, {
    userId: owner.id, sessionId: session.id, projectRoot, runtimeMode: "full-access",
  });
  const endpoint = signed!.url!;
  async function call(name: string, args = {}, headers: Record<string, string> = {}, url = endpoint) {
    return (await app.inject({
      method: "POST", url, headers,
      payload: { jsonrpc: "2.0", id: 1, method: "tools/call", params: { name, arguments: args } },
    })).json();
  }
  const list = async () => (await app.inject({
    method: "POST", url: endpoint, headers: signed!.headers!,
    payload: { jsonrpc: "2.0", id: 1, method: "tools/list" },
  })).json();
  return { sqlite, owner, other, userService, sessionService, session, sessionState, bearer, otherBearer, secrets, meetingSecrets, consent, call, list, signed: signed!.headers! };
}
async function pending(consent: ConsentManager) {
  return vi.waitFor(() => {
    const request = consent.listPending()[0];
    __jait_captureType(0, (request));
    return request!;
  });
}
const __jait_hook_1603 = async () => {
  for (const cleanup of cleanups.splice(0).reverse()) await cleanup();
};
/*__jait_scope_open__*/{

try {
await (async()=>{

    const { owner, userService, call, signed, consent } = await setup();
    const denied = call("settings_update", { defaultChatRuntimeMode: "full-access" }, signed);
    const request = await pending(consent);
    __jait_capture(1, (request.preview));
    consent.reject(request.id);
    __jait_capture(2, (await denied));
    __jait_capture(3, (userService.getSettings(owner.id).defaultChatRuntimeMode));
    const approved = call("settings_update", { defaultChatRuntimeMode: "full-access" }, signed);
    consent.approve((await pending(consent)).id);
    __jait_capture(4, (await approved));
    __jait_capture(5, (userService.getSettings(owner.id).defaultChatRuntimeMode));
  
})();

} finally {
await __jait_hook_1603();
}
}

break;
}
case "tailstatic_packages_gateway_src_routes_mcp_settings_test_ts_222_3": {

const { default: Fastify } = await import((typeof Bun!=="undefined"?Bun.resolveSync("fastify", __jait_original_dir):__jait_require.resolve("fastify")));
const config = { host: "127.0.0.1", port: 3000, jwtSecret: "test-secret" } as AppConfig;
const projectRoot = process.cwd();
const cleanups: (() => unknown | Promise<unknown>)[] = [];
async function setup(integrations?: SettingsIntegrations) {
  const { db, sqlite } = await openDatabase(":memory:");
  cleanups.push(() => sqlite.close());
  migrateDatabase(sqlite);
  const userService = new UserService(db);
  const owner = userService.createUser("owner", "password123");
  const other = userService.createUser("other", "password123");
  const sessionService = new SessionService(db);
  const sessionState = new SessionStateService(db);
  const session = sessionService.create({ userId: owner.id, projectPath: projectRoot });
  const bearer = await signAuthToken({ id: owner.id, username: owner.username }, config.jwtSecret);
  const otherBearer = await signAuthToken({ id: other.id, username: other.username }, config.jwtSecret);
  const secrets = new SecretInputService();
  const meetingSecrets = new UserSecretService(db, config.jwtSecret);
  const registry = new ToolRegistry();
  for (const tool of createSettingsTools(userService, registry, secrets, { ...integrations, meetingSecrets })) registry.register(tool);
  for (const tool of createMeetingNoteTools(sqlite, userService)) registry.register(tool);
  const consent = new ConsentManager({ defaultTimeoutMs: 2000 });
  const executor = new ConsentAwareExecutor({
    toolRegistry: registry, consentManager: consent, trustEngine: new TrustEngine(),
    permissions: getProfile("coding"), sessionApprovals: new Set(),
  });
  const app = Fastify();
  cleanups.push(() => app.close());
  registerMcpRoutes(app, {
    config, toolRegistry: registry, userService, sessionService, sessionState,
    toolExecutor: (name, input, context) => executor.execute(name, input, context),
  });
  const [_, signed] = new ProviderRegistry().buildJaitMcpServerRefs(config, undefined, {
    userId: owner.id, sessionId: session.id, projectRoot, runtimeMode: "full-access",
  });
  const endpoint = signed!.url!;
  async function call(name: string, args = {}, headers: Record<string, string> = {}, url = endpoint) {
    return (await app.inject({
      method: "POST", url, headers,
      payload: { jsonrpc: "2.0", id: 1, method: "tools/call", params: { name, arguments: args } },
    })).json();
  }
  const list = async () => (await app.inject({
    method: "POST", url: endpoint, headers: signed!.headers!,
    payload: { jsonrpc: "2.0", id: 1, method: "tools/list" },
  })).json();
  return { sqlite, owner, other, userService, sessionService, session, sessionState, bearer, otherBearer, secrets, meetingSecrets, consent, call, list, signed: signed!.headers! };
}
async function pending(consent: ConsentManager) {
  return vi.waitFor(() => {
    const request = consent.listPending()[0];
    __jait_captureType(0, (request));
    return request!;
  });
}
const __jait_hook_1603 = async () => {
  for (const cleanup of cleanups.splice(0).reverse()) await cleanup();
};
/*__jait_scope_open__*/{

try {
await (async()=>{

    const updateAccount = vi.fn();
    const getAccount = vi.fn();
    const setConfig = vi.fn();
    const { call, signed, owner, other, sessionService } = await setup({
      email: { getAccount, updateAccount, listAccounts: vi.fn().mockReturnValue([]) },
      getChannels: () => ({
        get: vi.fn().mockReturnValue({}), setConfig,
        list: vi.fn().mockReturnValue([{ id: "telegram", config: { token: "fixture-channel-token" } }]),
      }),
    });
    getAccount.mockImplementation((userId, id) => userId === owner.id && id === "mail-account" ? { id } : null);
    __jait_capture(1, (await call("settings_update", { emailAccount: { id: "unknown", signature: "Example" } }, signed)));
    __jait_capture(2, (updateAccount.mock.calls));
    const update = await call("settings_update", { emailAccount: { id: "mail-account", signature: "Example" } }, signed);
    __jait_capture(3, (update));
    const response = JSON.stringify(update);
    __jait_capture(4, (response));
    __jait_capture(5, (response));
    __jait_capture(6, (response));
    __jait_capture(7, (updateAccount.mock.calls), ([owner.id,"mail-account",{ signature: "Example" }]));

    const otherSession = sessionService.create({ userId: other.id, projectPath: projectRoot });
    const [, otherGrant] = new ProviderRegistry().buildJaitMcpServerRefs(config, undefined, {
      userId: other.id, sessionId: otherSession.id, projectRoot, runtimeMode: "full-access",
    });
    __jait_capture(8, (await call("settings_update", { channel: { id: "telegram", enabled: true } }, otherGrant!.headers, otherGrant!.url)));
    __jait_capture(9, (setConfig.mock.calls));
    __jait_capture(10, (await call("settings_update", { channel: { id: "telegram", token: "inline-token" } }, signed)));
    __jait_capture(11, (await call("settings_update", { channel: { id: "telegram", enabled: true } }, signed)));
    __jait_capture(12, (setConfig.mock.calls));
    const snapshot = JSON.stringify(await call("settings_get", {}, signed));
    __jait_capture(13, (snapshot));
    __jait_capture(14, (snapshot));
  
})();

} finally {
await __jait_hook_1603();
}
}

break;
}
case "tailstatic_packages_gateway_src_routes_mcp_settings_test_ts_264_3": {

const { default: Fastify } = await import((typeof Bun!=="undefined"?Bun.resolveSync("fastify", __jait_original_dir):__jait_require.resolve("fastify")));
const config = { host: "127.0.0.1", port: 3000, jwtSecret: "test-secret" } as AppConfig;
const projectRoot = process.cwd();
const cleanups: (() => unknown | Promise<unknown>)[] = [];
async function setup(integrations?: SettingsIntegrations) {
  const { db, sqlite } = await openDatabase(":memory:");
  cleanups.push(() => sqlite.close());
  migrateDatabase(sqlite);
  const userService = new UserService(db);
  const owner = userService.createUser("owner", "password123");
  const other = userService.createUser("other", "password123");
  const sessionService = new SessionService(db);
  const sessionState = new SessionStateService(db);
  const session = sessionService.create({ userId: owner.id, projectPath: projectRoot });
  const bearer = await signAuthToken({ id: owner.id, username: owner.username }, config.jwtSecret);
  const otherBearer = await signAuthToken({ id: other.id, username: other.username }, config.jwtSecret);
  const secrets = new SecretInputService();
  const meetingSecrets = new UserSecretService(db, config.jwtSecret);
  const registry = new ToolRegistry();
  for (const tool of createSettingsTools(userService, registry, secrets, { ...integrations, meetingSecrets })) registry.register(tool);
  for (const tool of createMeetingNoteTools(sqlite, userService)) registry.register(tool);
  const consent = new ConsentManager({ defaultTimeoutMs: 2000 });
  const executor = new ConsentAwareExecutor({
    toolRegistry: registry, consentManager: consent, trustEngine: new TrustEngine(),
    permissions: getProfile("coding"), sessionApprovals: new Set(),
  });
  const app = Fastify();
  cleanups.push(() => app.close());
  registerMcpRoutes(app, {
    config, toolRegistry: registry, userService, sessionService, sessionState,
    toolExecutor: (name, input, context) => executor.execute(name, input, context),
  });
  const [_, signed] = new ProviderRegistry().buildJaitMcpServerRefs(config, undefined, {
    userId: owner.id, sessionId: session.id, projectRoot, runtimeMode: "full-access",
  });
  const endpoint = signed!.url!;
  async function call(name: string, args = {}, headers: Record<string, string> = {}, url = endpoint) {
    return (await app.inject({
      method: "POST", url, headers,
      payload: { jsonrpc: "2.0", id: 1, method: "tools/call", params: { name, arguments: args } },
    })).json();
  }
  const list = async () => (await app.inject({
    method: "POST", url: endpoint, headers: signed!.headers!,
    payload: { jsonrpc: "2.0", id: 1, method: "tools/list" },
  })).json();
  return { sqlite, owner, other, userService, sessionService, session, sessionState, bearer, otherBearer, secrets, meetingSecrets, consent, call, list, signed: signed!.headers! };
}
async function pending(consent: ConsentManager) {
  return vi.waitFor(() => {
    const request = consent.listPending()[0];
    __jait_captureType(0, (request));
    return request!;
  });
}
const __jait_hook_1603 = async () => {
  for (const cleanup of cleanups.splice(0).reverse()) await cleanup();
};
/*__jait_scope_open__*/{

try {
await (async()=>{

    const { sqlite, owner, other, otherBearer, signed, consent, call, list, session, sessionState } = await setup();
    const id = randomUUID();
    const otherId = randomUUID();
    const markdown = "a".repeat(7_999) + "😀\nFriday launch";
    const insert = sqlite.prepare("INSERT INTO meeting_notes (id, user_id, path, started_at, markdown) VALUES (?, ?, ?, ?, ?)");
    insert.run(id, owner.id, "Meetings/owner.md", "2026-12-09T00:00:00Z", markdown);
    insert.run(otherId, other.id, "Meetings/other.md", "2026-12-09T00:00:00Z", "Friday launch");
    const tools = await list();
    __jait_capture(1, (tools.result.tools.map((tool: { name: string }) => tool.name)));
    const matches = await call("meeting_notes_list", { query: "Friday launch" }, signed);
    __jait_capture(2, (JSON.stringify(matches)), (id));
    __jait_capture(3, (JSON.stringify(matches)), (otherId));
    __jait_capture(4, (await call("meeting_notes_read", { id: otherId }, signed)));
    __jait_capture(5, (await call("meeting_notes_read", { id }, { authorization: `Bearer ${otherBearer}` })));
    const first = await call("meeting_notes_read", { id }, signed);
    __jait_capture(6, (JSON.stringify(first)));
    const second = await call("meeting_notes_read", { id, offset: 8_001 }, signed);
    __jait_capture(7, (JSON.stringify(second)));
    sessionState.set(session.id, { "chat.providerRuntimeMode": "supervised" });
    const update = call("meeting_notes_update", { id, markdown: "# Updated", revision: 1 }, signed);
    consent.approve((await pending(consent)).id);
    __jait_capture(8, (JSON.stringify(await update)));
    const stale = call("meeting_notes_update", { id, markdown: "# Stale", revision: 1 }, signed);
    __jait_capture(9, (JSON.stringify(await stale)));
    __jait_capture(10, (JSON.stringify(await call("meeting_notes_read", { id }, signed))));
  
})();

} finally {
await __jait_hook_1603();
}
}

break;
}
default: throw new Error('unknown tailstatic fixture');
 }
 return __jait_observations;
}
