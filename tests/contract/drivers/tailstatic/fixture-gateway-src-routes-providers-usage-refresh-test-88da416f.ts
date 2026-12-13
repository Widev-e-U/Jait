// Translated fixture from packages/gateway/src/routes/providers-usage-refresh.test.ts; expected literals are in tail_static.rs.

import { loadConfig } from "../../../../packages/gateway/src/config.js";
import { ProviderRegistry } from "../../../../packages/gateway/src/providers/registry.js";
import { signAuthToken } from "../../../../packages/gateway/src/security/http-auth.js";
import type { ProviderUsageSnapshot } from "../../../../packages/gateway/src/services/provider-usage.js";
import { registerProviderRoutes } from "../../../../packages/gateway/src/routes/providers.js";
import { vi } from '../tailmock.ts';
import { createRequire as __jait_createRequire } from 'node:module';
import { observe as __jait_observe } from '../tailtransport.ts';
import { mkdir as __jait_mkdir } from 'node:fs/promises';
import { fileURLToPath as __jait_fileURLToPath } from 'node:url';
const __jait_original_url=new URL("../../../../packages/gateway/src/routes/providers-usage-refresh.test.ts",import.meta.url).href;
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
case "tailstatic_packages_gateway_src_routes_providers_usage_refresh_test_ts_70_3": {

const { default: Fastify } = await import((typeof Bun!=="undefined"?Bun.resolveSync("fastify", __jait_original_dir):__jait_require.resolve("fastify")));
const account = { id: "codex-1", providerType: "codex", label: "Work", nodeId: "gateway" };
function quota(overrides: Partial<ProviderUsageSnapshot>): ProviderUsageSnapshot {
  return {
    accountId: account.id,
    rateLimitType: "five_hour",
    providerType: "codex",
    status: "allowed",
    utilization: 0.4,
    resetsAt: null,
    isUsingOverage: false,
    updatedAt: "2026-10-18T19:00:00.000Z",
    planType: "team",
    windowDurationMins: 300,
    resetSource: null,
    credits: null,
    resetCredits: null,
    models: [],
    activityCost: null,
    accountLabel: null,
    ...overrides,
  };
}
async function setup(
  reads: ProviderUsageSnapshot[][],
  providerType = "codex",
  nodeId = "gateway",
  apiKeys: Record<string, string> = {},
) {
  const config = loadConfig();
  const token = await signAuthToken({ id: "user-1", username: "test" }, config.jwtSecret);
  let readIndex = 0;
  // Every readUsageSummary() call performs exactly one DB read; a forced read
  // happens first, then the local read used to rebuild the response.
  const listForUser = vi.fn(() => reads[Math.min(readIndex++, reads.length - 1)] ?? []);
  const proxyProviderOp = vi.fn(async () => ({ rateLimits: {} }));
  const refreshUsage = vi.fn(async (_userId: string, _options: { force?: boolean }): Promise<Record<string, string>> => ({}));
  const app = Fastify({ logger: false });
  registerProviderRoutes(app, config, {
    providerRegistry: new ProviderRegistry(),
    providerAccountService: { list: () => [{ ...account, providerType, nodeId }], refreshUsage } as never,
    providerUsageService: { listForUser, recordUsage: vi.fn(), recordOpenCodeGoUsage: vi.fn() } as never,
    userService: { getSettings: () => ({ apiKeys }) } as never,
    ws: {
      getFsNodes: () => [{ id: "windows", providers: ["codex"] }],
      getNodeRegistry: () => ({ nodes: [{ id: "windows", name: "Windows PC" }] }),
      proxyProviderOp,
    } as never,
  });
  const request = (refresh: string) => app.inject({
    method: "GET",
    url: `/api/provider-usage/summary?refresh=${refresh}`,
    headers: { authorization: `Bearer ${token}` },
  });
  return { app, request, refreshUsage, proxyProviderOp };
}
const __jait_hook_1004 = () => { vi.unstubAllGlobals(); };
/*__jait_scope_open__*/{

try {
await (async()=>{

    const live = quota({ providerType: "claude-code", status: "rejected", utilization: 1 });
    const { app, request } = await setup([[live], []], "claude-code");
    try {
      const response = await request("force");
      __jait_capture(0, (response.statusCode));
      const body = response.json() as { profiles: Array<{ quotas: ProviderUsageSnapshot[] }> };
      __jait_capture(1, (body.profiles[0].quotas));
      __jait_capture(2, (body.profiles[0].quotas[0]));
    } finally { await app.close(); }
  
})();

} finally {
await __jait_hook_1004();
}
}

break;
}
case "tailstatic_packages_gateway_src_routes_providers_usage_refresh_test_ts_82_3": {

const { default: Fastify } = await import((typeof Bun!=="undefined"?Bun.resolveSync("fastify", __jait_original_dir):__jait_require.resolve("fastify")));
const account = { id: "codex-1", providerType: "codex", label: "Work", nodeId: "gateway" };
function quota(overrides: Partial<ProviderUsageSnapshot>): ProviderUsageSnapshot {
  return {
    accountId: account.id,
    rateLimitType: "five_hour",
    providerType: "codex",
    status: "allowed",
    utilization: 0.4,
    resetsAt: null,
    isUsingOverage: false,
    updatedAt: "2026-10-18T19:00:00.000Z",
    planType: "team",
    windowDurationMins: 300,
    resetSource: null,
    credits: null,
    resetCredits: null,
    models: [],
    activityCost: null,
    accountLabel: null,
    ...overrides,
  };
}
async function setup(
  reads: ProviderUsageSnapshot[][],
  providerType = "codex",
  nodeId = "gateway",
  apiKeys: Record<string, string> = {},
) {
  const config = loadConfig();
  const token = await signAuthToken({ id: "user-1", username: "test" }, config.jwtSecret);
  let readIndex = 0;
  // Every readUsageSummary() call performs exactly one DB read; a forced read
  // happens first, then the local read used to rebuild the response.
  const listForUser = vi.fn(() => reads[Math.min(readIndex++, reads.length - 1)] ?? []);
  const proxyProviderOp = vi.fn(async () => ({ rateLimits: {} }));
  const refreshUsage = vi.fn(async (_userId: string, _options: { force?: boolean }): Promise<Record<string, string>> => ({}));
  const app = Fastify({ logger: false });
  registerProviderRoutes(app, config, {
    providerRegistry: new ProviderRegistry(),
    providerAccountService: { list: () => [{ ...account, providerType, nodeId }], refreshUsage } as never,
    providerUsageService: { listForUser, recordUsage: vi.fn(), recordOpenCodeGoUsage: vi.fn() } as never,
    userService: { getSettings: () => ({ apiKeys }) } as never,
    ws: {
      getFsNodes: () => [{ id: "windows", providers: ["codex"] }],
      getNodeRegistry: () => ({ nodes: [{ id: "windows", name: "Windows PC" }] }),
      proxyProviderOp,
    } as never,
  });
  const request = (refresh: string) => app.inject({
    method: "GET",
    url: `/api/provider-usage/summary?refresh=${refresh}`,
    headers: { authorization: `Bearer ${token}` },
  });
  return { app, request, refreshUsage, proxyProviderOp };
}
const __jait_hook_1004 = () => { vi.unstubAllGlobals(); };
/*__jait_scope_open__*/{

try {
await (async()=>{

    const refreshed = quota({ status: "allowed", utilization: 0.63, updatedAt: "2026-10-18T19:00:00.000Z" });
    const newerLocal = quota({ status: "rejected", utilization: 1, updatedAt: "2026-10-18T19:05:00.000Z" });
    const { app, request } = await setup([[refreshed], [newerLocal]]);
    try {
      const response = await request("force");
      const body = response.json() as { profiles: Array<{ quotas: ProviderUsageSnapshot[] }> };
      __jait_capture(0, (body.profiles[0].quotas));
      __jait_capture(1, (body.profiles[0].quotas[0]));
    } finally { await app.close(); }
  
})();

} finally {
await __jait_hook_1004();
}
}

break;
}
case "tailstatic_packages_gateway_src_routes_providers_usage_refresh_test_ts_94_3": {

const { default: Fastify } = await import((typeof Bun!=="undefined"?Bun.resolveSync("fastify", __jait_original_dir):__jait_require.resolve("fastify")));
const account = { id: "codex-1", providerType: "codex", label: "Work", nodeId: "gateway" };
function quota(overrides: Partial<ProviderUsageSnapshot>): ProviderUsageSnapshot {
  return {
    accountId: account.id,
    rateLimitType: "five_hour",
    providerType: "codex",
    status: "allowed",
    utilization: 0.4,
    resetsAt: null,
    isUsingOverage: false,
    updatedAt: "2026-10-18T19:00:00.000Z",
    planType: "team",
    windowDurationMins: 300,
    resetSource: null,
    credits: null,
    resetCredits: null,
    models: [],
    activityCost: null,
    accountLabel: null,
    ...overrides,
  };
}
async function setup(
  reads: ProviderUsageSnapshot[][],
  providerType = "codex",
  nodeId = "gateway",
  apiKeys: Record<string, string> = {},
) {
  const config = loadConfig();
  const token = await signAuthToken({ id: "user-1", username: "test" }, config.jwtSecret);
  let readIndex = 0;
  // Every readUsageSummary() call performs exactly one DB read; a forced read
  // happens first, then the local read used to rebuild the response.
  const listForUser = vi.fn(() => reads[Math.min(readIndex++, reads.length - 1)] ?? []);
  const proxyProviderOp = vi.fn(async () => ({ rateLimits: {} }));
  const refreshUsage = vi.fn(async (_userId: string, _options: { force?: boolean }): Promise<Record<string, string>> => ({}));
  const app = Fastify({ logger: false });
  registerProviderRoutes(app, config, {
    providerRegistry: new ProviderRegistry(),
    providerAccountService: { list: () => [{ ...account, providerType, nodeId }], refreshUsage } as never,
    providerUsageService: { listForUser, recordUsage: vi.fn(), recordOpenCodeGoUsage: vi.fn() } as never,
    userService: { getSettings: () => ({ apiKeys }) } as never,
    ws: {
      getFsNodes: () => [{ id: "windows", providers: ["codex"] }],
      getNodeRegistry: () => ({ nodes: [{ id: "windows", name: "Windows PC" }] }),
      proxyProviderOp,
    } as never,
  });
  const request = (refresh: string) => app.inject({
    method: "GET",
    url: `/api/provider-usage/summary?refresh=${refresh}`,
    headers: { authorization: `Bearer ${token}` },
  });
  return { app, request, refreshUsage, proxyProviderOp };
}
const __jait_hook_1004 = () => { vi.unstubAllGlobals(); };
/*__jait_scope_open__*/{

try {
await (async()=>{

    const old = quota({ planType: "plus" });
    const current = quota({ rateLimitType: "seven_day", planType: "prolite", utilization: 0 });
    const { app, request, refreshUsage } = await setup([[old], [old], [current]]);
    try {
      await request("force");
      const response = await request("1");
      __jait_capture(0, (refreshUsage.mock.calls));
      __jait_capture(1, (response.json().profiles[0]), ({ planType: "prolite", quotas: [current] }));
    } finally { await app.close(); }
  
})();

} finally {
await __jait_hook_1004();
}
}

break;
}
case "tailstatic_packages_gateway_src_routes_providers_usage_refresh_test_ts_106_3": {

const { default: Fastify } = await import((typeof Bun!=="undefined"?Bun.resolveSync("fastify", __jait_original_dir):__jait_require.resolve("fastify")));
const account = { id: "codex-1", providerType: "codex", label: "Work", nodeId: "gateway" };
function quota(overrides: Partial<ProviderUsageSnapshot>): ProviderUsageSnapshot {
  return {
    accountId: account.id,
    rateLimitType: "five_hour",
    providerType: "codex",
    status: "allowed",
    utilization: 0.4,
    resetsAt: null,
    isUsingOverage: false,
    updatedAt: "2026-10-18T19:00:00.000Z",
    planType: "team",
    windowDurationMins: 300,
    resetSource: null,
    credits: null,
    resetCredits: null,
    models: [],
    activityCost: null,
    accountLabel: null,
    ...overrides,
  };
}
async function setup(
  reads: ProviderUsageSnapshot[][],
  providerType = "codex",
  nodeId = "gateway",
  apiKeys: Record<string, string> = {},
) {
  const config = loadConfig();
  const token = await signAuthToken({ id: "user-1", username: "test" }, config.jwtSecret);
  let readIndex = 0;
  // Every readUsageSummary() call performs exactly one DB read; a forced read
  // happens first, then the local read used to rebuild the response.
  const listForUser = vi.fn(() => reads[Math.min(readIndex++, reads.length - 1)] ?? []);
  const proxyProviderOp = vi.fn(async () => ({ rateLimits: {} }));
  const refreshUsage = vi.fn(async (_userId: string, _options: { force?: boolean }): Promise<Record<string, string>> => ({}));
  const app = Fastify({ logger: false });
  registerProviderRoutes(app, config, {
    providerRegistry: new ProviderRegistry(),
    providerAccountService: { list: () => [{ ...account, providerType, nodeId }], refreshUsage } as never,
    providerUsageService: { listForUser, recordUsage: vi.fn(), recordOpenCodeGoUsage: vi.fn() } as never,
    userService: { getSettings: () => ({ apiKeys }) } as never,
    ws: {
      getFsNodes: () => [{ id: "windows", providers: ["codex"] }],
      getNodeRegistry: () => ({ nodes: [{ id: "windows", name: "Windows PC" }] }),
      proxyProviderOp,
    } as never,
  });
  const request = (refresh: string) => app.inject({
    method: "GET",
    url: `/api/provider-usage/summary?refresh=${refresh}`,
    headers: { authorization: `Bearer ${token}` },
  });
  return { app, request, refreshUsage, proxyProviderOp };
}
const __jait_hook_1004 = () => { vi.unstubAllGlobals(); };
/*__jait_scope_open__*/{

try {
await (async()=>{

    const { app, request, refreshUsage } = await setup([[quota({})]]);
    try {
      await request("force");
      await request("force");
      __jait_capture(0, (refreshUsage.mock.calls));
      __jait_capture(1, (refreshUsage.mock.calls));
    } finally { await app.close(); }
  
})();

} finally {
await __jait_hook_1004();
}
}

break;
}
case "tailstatic_packages_gateway_src_routes_providers_usage_refresh_test_ts_116_3": {

const { default: Fastify } = await import((typeof Bun!=="undefined"?Bun.resolveSync("fastify", __jait_original_dir):__jait_require.resolve("fastify")));
const account = { id: "codex-1", providerType: "codex", label: "Work", nodeId: "gateway" };
function quota(overrides: Partial<ProviderUsageSnapshot>): ProviderUsageSnapshot {
  return {
    accountId: account.id,
    rateLimitType: "five_hour",
    providerType: "codex",
    status: "allowed",
    utilization: 0.4,
    resetsAt: null,
    isUsingOverage: false,
    updatedAt: "2026-10-18T19:00:00.000Z",
    planType: "team",
    windowDurationMins: 300,
    resetSource: null,
    credits: null,
    resetCredits: null,
    models: [],
    activityCost: null,
    accountLabel: null,
    ...overrides,
  };
}
async function setup(
  reads: ProviderUsageSnapshot[][],
  providerType = "codex",
  nodeId = "gateway",
  apiKeys: Record<string, string> = {},
) {
  const config = loadConfig();
  const token = await signAuthToken({ id: "user-1", username: "test" }, config.jwtSecret);
  let readIndex = 0;
  // Every readUsageSummary() call performs exactly one DB read; a forced read
  // happens first, then the local read used to rebuild the response.
  const listForUser = vi.fn(() => reads[Math.min(readIndex++, reads.length - 1)] ?? []);
  const proxyProviderOp = vi.fn(async () => ({ rateLimits: {} }));
  const refreshUsage = vi.fn(async (_userId: string, _options: { force?: boolean }): Promise<Record<string, string>> => ({}));
  const app = Fastify({ logger: false });
  registerProviderRoutes(app, config, {
    providerRegistry: new ProviderRegistry(),
    providerAccountService: { list: () => [{ ...account, providerType, nodeId }], refreshUsage } as never,
    providerUsageService: { listForUser, recordUsage: vi.fn(), recordOpenCodeGoUsage: vi.fn() } as never,
    userService: { getSettings: () => ({ apiKeys }) } as never,
    ws: {
      getFsNodes: () => [{ id: "windows", providers: ["codex"] }],
      getNodeRegistry: () => ({ nodes: [{ id: "windows", name: "Windows PC" }] }),
      proxyProviderOp,
    } as never,
  });
  const request = (refresh: string) => app.inject({
    method: "GET",
    url: `/api/provider-usage/summary?refresh=${refresh}`,
    headers: { authorization: `Bearer ${token}` },
  });
  return { app, request, refreshUsage, proxyProviderOp };
}
const __jait_hook_1004 = () => { vi.unstubAllGlobals(); };
/*__jait_scope_open__*/{

try {
await (async()=>{

    const { app, request, proxyProviderOp } = await setup([[quota({})]], "codex", "windows");
    try {
      const response = await request("force");
      __jait_capture(0, (response.statusCode));
      __jait_capture(1, (proxyProviderOp.mock.calls));
      __jait_capture(2, (response.json().profiles[0]));
    } finally { await app.close(); }
  
})();

} finally {
await __jait_hook_1004();
}
}

break;
}
case "tailstatic_packages_gateway_src_routes_providers_usage_refresh_test_ts_126_3": {

const { default: Fastify } = await import((typeof Bun!=="undefined"?Bun.resolveSync("fastify", __jait_original_dir):__jait_require.resolve("fastify")));
const account = { id: "codex-1", providerType: "codex", label: "Work", nodeId: "gateway" };
function quota(overrides: Partial<ProviderUsageSnapshot>): ProviderUsageSnapshot {
  return {
    accountId: account.id,
    rateLimitType: "five_hour",
    providerType: "codex",
    status: "allowed",
    utilization: 0.4,
    resetsAt: null,
    isUsingOverage: false,
    updatedAt: "2026-10-18T19:00:00.000Z",
    planType: "team",
    windowDurationMins: 300,
    resetSource: null,
    credits: null,
    resetCredits: null,
    models: [],
    activityCost: null,
    accountLabel: null,
    ...overrides,
  };
}
async function setup(
  reads: ProviderUsageSnapshot[][],
  providerType = "codex",
  nodeId = "gateway",
  apiKeys: Record<string, string> = {},
) {
  const config = loadConfig();
  const token = await signAuthToken({ id: "user-1", username: "test" }, config.jwtSecret);
  let readIndex = 0;
  // Every readUsageSummary() call performs exactly one DB read; a forced read
  // happens first, then the local read used to rebuild the response.
  const listForUser = vi.fn(() => reads[Math.min(readIndex++, reads.length - 1)] ?? []);
  const proxyProviderOp = vi.fn(async () => ({ rateLimits: {} }));
  const refreshUsage = vi.fn(async (_userId: string, _options: { force?: boolean }): Promise<Record<string, string>> => ({}));
  const app = Fastify({ logger: false });
  registerProviderRoutes(app, config, {
    providerRegistry: new ProviderRegistry(),
    providerAccountService: { list: () => [{ ...account, providerType, nodeId }], refreshUsage } as never,
    providerUsageService: { listForUser, recordUsage: vi.fn(), recordOpenCodeGoUsage: vi.fn() } as never,
    userService: { getSettings: () => ({ apiKeys }) } as never,
    ws: {
      getFsNodes: () => [{ id: "windows", providers: ["codex"] }],
      getNodeRegistry: () => ({ nodes: [{ id: "windows", name: "Windows PC" }] }),
      proxyProviderOp,
    } as never,
  });
  const request = (refresh: string) => app.inject({
    method: "GET",
    url: `/api/provider-usage/summary?refresh=${refresh}`,
    headers: { authorization: `Bearer ${token}` },
  });
  return { app, request, refreshUsage, proxyProviderOp };
}
const __jait_hook_1004 = () => { vi.unstubAllGlobals(); };
/*__jait_scope_open__*/{

try {
await (async()=>{

    let backendStarted!: () => void;
    const backendRequest = new Promise<void>((resolve) => { backendStarted = resolve; });
    const window = { status: "ok", percent: 10, resetsAt: "2026-10-09T12:00:00Z" };
    vi.stubGlobal("fetch", vi.fn(async () => {
      backendStarted();
      return Response.json({ usage: { rolling: window, weekly: window, monthly: window } });
    }));
    const { app, request, refreshUsage } = await setup([[quota({})]], "codex", "gateway", { OPENCODE_GO_API_KEY: "go-key" });
    // The account refresh can only finish after the backend refresh has started.
    refreshUsage.mockImplementation(() => Promise.race([
      backendRequest.then(() => ({ [account.id]: "Codex usage request timed out" })),
      new Promise<never>((_, reject) => setTimeout(() => reject(new Error("backend refresh waited for accounts")), 1_000)),
    ]));
    try {
      const response = await request("force");
      __jait_capture(0, (response.statusCode));
      __jait_capture(1, (response.json().profiles.map((profile: { id: string; error: string | null }) => [profile.id, profile.error])), ([[account.id, "Codex usage request timed out"], ["jait-backend:user-1:opencode-go", null]]));
    } finally { await app.close(); }
  
})();

} finally {
await __jait_hook_1004();
}
}

break;
}
default: throw new Error('unknown tailstatic fixture');
 }
 return __jait_observations;
}
