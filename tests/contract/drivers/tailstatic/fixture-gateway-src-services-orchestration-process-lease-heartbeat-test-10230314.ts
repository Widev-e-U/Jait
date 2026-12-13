// Translated fixture from packages/gateway/src/services/orchestration/process-lease-heartbeat.test.ts; expected literals are in tail_static.rs.
import { mkdir, mkdtemp, readFile, rm, writeFile } from "node:fs/promises";
import { join, resolve } from "node:path";
import { type JaitDB, migrateDatabase, openDatabase } from "../../../../packages/gateway/src/db/connection.js";
import type { SqliteDatabase } from "../../../../packages/gateway/src/db/sqlite-shim.js";
import { inertWorkspaces } from "../../../../packages/gateway/src/services/orchestration/inert-workspaces.js";
import { OrchestrationService, type TaskExecutionInput } from "../../../../packages/gateway/src/services/orchestration/orchestrator.js";
import { FileOrchestrationLease, type OrchestrationLease } from "../../../../packages/gateway/src/services/orchestration/process-lease.js";
import { vi } from '../tailmock.ts';
import { createRequire as __jait_createRequire } from 'node:module';
import { observe as __jait_observe } from '../tailtransport.ts';
import { mkdir as __jait_mkdir } from 'node:fs/promises';
import { fileURLToPath as __jait_fileURLToPath } from 'node:url';
const __jait_original_url=new URL("../../../../packages/gateway/src/services/orchestration/process-lease-heartbeat.test.ts",import.meta.url).href;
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
case "tailstatic_packages_gateway_src_services_orchestration_process_lease_heartbeat_test_ts_32_3": {


async function artifactsRoot(): Promise<string> {
  const root = resolve(__jait_original_dir, "../../../../../.jait/artifacts");
  await mkdir(root, { recursive: true });
  return root;
}
/*__jait_scope_open__*/{
let dir: string;
let path: string;
let clock = 1_000_000;
const now = () => clock;
const __jait_hook_901 = async () => {
    dir = await mkdtemp(join(await artifactsRoot(), "jait-lease-hb-"));
    path = join(dir, "orchestration.lease.json");
    clock = 1_000_000;
  };
const __jait_hook_1080 = async () => {
    await rm(dir, { recursive: true, force: true });
  };
await __jait_hook_901();
try {
await (async()=>{

    const remote = new FileOrchestrationLease(path, { host: "host-a", pid: 10, isAlive: () => true, now, staleMs: 30_000 });
    // On this host, the remote pid number happens to be dead; it must not matter.
    const local = new FileOrchestrationLease(path, { host: "host-b", pid: 10, isAlive: () => false, now, staleMs: 30_000 });
    __jait_capture(0, (remote.acquire()));
    __jait_capture(1, (local.acquire()));
    clock += 20_000;
    __jait_capture(2, (remote.renew()));
    clock += 20_000;
    __jait_capture(3, (local.acquire()));
    clock += 31_000;
    __jait_capture(4, (local.acquire()));
    // The old holder learns it lost the lease at its next renewal or check.
    __jait_capture(5, (remote.holds()));
    __jait_capture(6, (remote.renew()));
  
})();

} finally {
await __jait_hook_1080();
}
}

break;
}
case "tailstatic_packages_gateway_src_services_orchestration_process_lease_heartbeat_test_ts_49_3": {


async function artifactsRoot(): Promise<string> {
  const root = resolve(__jait_original_dir, "../../../../../.jait/artifacts");
  await mkdir(root, { recursive: true });
  return root;
}
/*__jait_scope_open__*/{
let dir: string;
let path: string;
let clock = 1_000_000;
const now = () => clock;
const __jait_hook_901 = async () => {
    dir = await mkdtemp(join(await artifactsRoot(), "jait-lease-hb-"));
    path = join(dir, "orchestration.lease.json");
    clock = 1_000_000;
  };
const __jait_hook_1080 = async () => {
    await rm(dir, { recursive: true, force: true });
  };
await __jait_hook_901();
try {
await (async()=>{

    const hung = new FileOrchestrationLease(path, { host: "h", pid: 1, isAlive: () => true, now, staleMs: 30_000 });
    const standby = new FileOrchestrationLease(path, { host: "h", pid: 2, isAlive: () => true, now, staleMs: 30_000 });
    __jait_capture(0, (hung.acquire()));
    __jait_capture(1, (standby.acquire()));
    clock += 31_000;
    __jait_capture(2, (standby.acquire()));
  
})();

} finally {
await __jait_hook_1080();
}
}

break;
}
case "tailstatic_packages_gateway_src_services_orchestration_process_lease_heartbeat_test_ts_58_3": {


async function artifactsRoot(): Promise<string> {
  const root = resolve(__jait_original_dir, "../../../../../.jait/artifacts");
  await mkdir(root, { recursive: true });
  return root;
}
/*__jait_scope_open__*/{
let dir: string;
let path: string;
let clock = 1_000_000;
const now = () => clock;
const __jait_hook_901 = async () => {
    dir = await mkdtemp(join(await artifactsRoot(), "jait-lease-hb-"));
    path = join(dir, "orchestration.lease.json");
    clock = 1_000_000;
  };
const __jait_hook_1080 = async () => {
    await rm(dir, { recursive: true, force: true });
  };
await __jait_hook_901();
try {
await (async()=>{

    await writeFile(path, JSON.stringify({ pid: 77, token: "old" }));
    const alive = new FileOrchestrationLease(path, { host: "h", pid: 2, isAlive: () => true, now });
    __jait_capture(0, (alive.acquire()));
    const dead = new FileOrchestrationLease(path, { host: "h", pid: 2, isAlive: () => false, now });
    __jait_capture(1, (dead.acquire()));
    __jait_capture(2, (JSON.parse(await readFile(path, "utf8"))), ({ pid: 2, host: "h", heartbeatAt: clock }));
  
})();

} finally {
await __jait_hook_1080();
}
}

break;
}
case "tailstatic_packages_gateway_src_services_orchestration_process_lease_heartbeat_test_ts_84_3": {


async function artifactsRoot(): Promise<string> {
  const root = resolve(__jait_original_dir, "../../../../../.jait/artifacts");
  await mkdir(root, { recursive: true });
  return root;
}
/*__jait_scope_open__*/{
let sqlite: SqliteDatabase;
let db: JaitDB;
const __jait_hook_3193 = async () => {
    const opened = await openDatabase(":memory:");
    sqlite = opened.sqlite;
    db = opened.db;
    migrateDatabase(sqlite);
  };
const __jait_hook_3355 = () => {
    vi.useRealTimers();
    sqlite.close();
  };
await __jait_hook_3193();
try {
await (async()=>{

    let held = true;
    const lease: OrchestrationLease = { acquire: () => held, release: () => undefined, holds: () => held, renew: () => held, heartbeatMs: 0 };
    const execute = vi.fn(async (input: TaskExecutionInput) => ({
      taskId: input.taskId, attemptId: input.attemptId, status: "completed", summary: "done", changedFiles: [], artifacts: [], followUps: [],
    }));
    const events: Array<{ owner: boolean; reason: string }> = [];
    const service = new OrchestrationService({
      db, executor: { execute }, verifier: { run: async () => ({ passed: true, detail: "ok" }) }, workspaces: inertWorkspaces,
      lease, leaseRetryMs: 0, worktreeSweepMs: 0, onOwnership: (event) => events.push(event),
    });
    __jait_capture(0, (service.acquireOwnership()));
    held = false;
    const run = service.createRun("owner", {
      title: "fenced",
      tasks: [{ id: "A", title: "A", verification: [{ id: "g", label: "g", check: { kind: "artifact", path: "x" } }], resources: {} }],
    });
    await service.settle();
    __jait_capture(1, (execute.mock.calls));
    __jait_capture(2, (service.isOwner()));
    __jait_capture(3, (service.getRun("owner", run.id).tasks[0]?.state));
    __jait_capture(4, (events));
    await service.close();
  
})();

} finally {
await __jait_hook_3355();
}
}

break;
}
case "tailstatic_packages_gateway_src_services_orchestration_process_lease_heartbeat_test_ts_109_3": {


async function artifactsRoot(): Promise<string> {
  const root = resolve(__jait_original_dir, "../../../../../.jait/artifacts");
  await mkdir(root, { recursive: true });
  return root;
}
/*__jait_scope_open__*/{
let sqlite: SqliteDatabase;
let db: JaitDB;
const __jait_hook_3193 = async () => {
    const opened = await openDatabase(":memory:");
    sqlite = opened.sqlite;
    db = opened.db;
    migrateDatabase(sqlite);
  };
const __jait_hook_3355 = () => {
    vi.useRealTimers();
    sqlite.close();
  };
await __jait_hook_3193();
try {
await (async()=>{

    vi.useFakeTimers();
    let renewals = 0;
    let keep = true;
    const lease: OrchestrationLease = {
      acquire: () => true, release: () => undefined, holds: () => keep,
      renew: () => { renewals += 1; return keep; }, heartbeatMs: 1_000,
    };
    let stopped: AbortSignal | undefined;
    const service = new OrchestrationService({
      db,
      executor: { execute: (input) => { stopped = input.signal; return new Promise((_resolve, reject) => input.signal.addEventListener("abort", () => reject(new Error("stopped")))); } },
      workspaces: inertWorkspaces, lease, leaseRetryMs: 0, worktreeSweepMs: 0,
    });
    service.acquireOwnership();
    service.createRun("owner", {
      title: "heartbeat",
      tasks: [{ id: "A", title: "A", verification: [{ id: "g", label: "g", check: { kind: "artifact", path: "x" } }], resources: {} }],
    });
    await vi.advanceTimersByTimeAsync(2_500);
    __jait_capture(0, (renewals));
    __jait_capture(1, (stopped?.aborted));
    keep = false;
    await vi.advanceTimersByTimeAsync(1_000);
    __jait_capture(2, (service.isOwner()));
    __jait_capture(3, (stopped?.aborted));
    vi.useRealTimers();
    await service.close();
  
})();

} finally {
await __jait_hook_3355();
}
}

break;
}
default: throw new Error('unknown tailstatic fixture');
 }
 return __jait_observations;
}
