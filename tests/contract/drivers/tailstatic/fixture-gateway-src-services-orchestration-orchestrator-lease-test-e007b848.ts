// Translated fixture from packages/gateway/src/services/orchestration/orchestrator-lease.test.ts; expected literals are in tail_static.rs.
import { existsSync } from "node:fs";
import { mkdir, mkdtemp, rm } from "node:fs/promises";
import { join, resolve } from "node:path";
import type { VerificationGate } from "@jait/shared/types";
import { type JaitDB, migrateDatabase, openDatabase } from "../../../../packages/gateway/src/db/connection.js";
import type { SqliteDatabase } from "../../../../packages/gateway/src/db/sqlite-shim.js";
import { inertWorkspaces } from "../../../../packages/gateway/src/services/orchestration/inert-workspaces.js";
import {
  OrchestrationConflictError,
  OrchestrationService,
  type OwnershipEvent,
  type TaskExecutionInput,
  type TaskExecutor,
  type VerificationRunner,
} from "../../../../packages/gateway/src/services/orchestration/orchestrator.js";
import { FileOrchestrationLease, LEASE_FILE_NAME } from "../../../../packages/gateway/src/services/orchestration/process-lease.js";
import { createRequire as __jait_createRequire } from 'node:module';
import { observe as __jait_observe } from '../tailtransport.ts';
import { mkdir as __jait_mkdir } from 'node:fs/promises';
import { fileURLToPath as __jait_fileURLToPath } from 'node:url';
const __jait_original_url=new URL("../../../../packages/gateway/src/services/orchestration/orchestrator-lease.test.ts",import.meta.url).href;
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
case "tailstatic_packages_gateway_src_services_orchestration_orchestrator_lease_test_ts_120_3": {


async function workflowArtifactsRoot(): Promise<string> {
  const root = resolve(__jait_original_dir, "../../../../../.jait/artifacts");
  await mkdir(root, { recursive: true });
  return root;
}
const USER = "user-1";
const OWNER_PID = 4001;
const STANDBY_PID = 4002;
let sqlite: SqliteDatabase;
let db: JaitDB;
let leaseDir: string;
const passingVerifier: VerificationRunner = { run: async () => ({ passed: true, detail: "ok" }) };
const neverCalled: TaskExecutor = {
  execute: async () => {
    throw new Error("a standby process must not dispatch");
  },
};
function gate(): VerificationGate {
  return { id: "check", label: "output exists", check: { kind: "artifact", path: "out/result.txt" } };
}
function task(id: string, extra: Record<string, unknown> = {}): Record<string, unknown> {
  return { id, title: `Task ${id}`, description: "", dependsOn: [], verification: [gate()], ...extra };
}
function report(input: TaskExecutionInput): Record<string, unknown> {
  return {
    taskId: input.taskId,
    attemptId: input.attemptId,
    status: "completed",
    summary: `${input.taskId} done`,
    changedFiles: [],
    artifacts: [],
    followUps: [],
  };
}
function stateOf(view: { tasks: Array<{ taskId: string; state: string }> }, taskId: string): string | undefined {
  return view.tasks.find((item) => item.taskId === taskId)?.state;
}
function flush(): Promise<void> {
  return new Promise((resolve) => setTimeout(resolve, 0));
}
function abortableExecutor() {
  const started: TaskExecutionInput[] = [];
  const executor: TaskExecutor = {
    execute: (input) =>
      new Promise((_resolve, reject) => {
        started.push(input);
        input.signal.addEventListener("abort", () => reject(input.signal.reason), { once: true });
      }),
  };
  return { executor, started };
}
const leaseFile = () => join(leaseDir, LEASE_FILE_NAME);
const aliveSet = (...alive: number[]) => (pid: number) => alive.includes(pid);
function serviceAs(pid: number, executor: TaskExecutor, options: {
  alive?: (pid: number) => boolean;
  onOwnership?: (event: OwnershipEvent) => void;
} = {}): OrchestrationService {
  return new OrchestrationService({
    db,
    executor,
    verifier: passingVerifier,
    workspaces: inertWorkspaces,
    isHalted: () => false,
    lease: new FileOrchestrationLease(leaseFile(), { pid, isAlive: options.alive ?? aliveSet(OWNER_PID) }),
    leaseRetryMs: 0,
    onOwnership: options.onOwnership,
  });
}
const __jait_hook_1235 = async () => {
  const opened = await openDatabase(":memory:");
  sqlite = opened.sqlite;
  db = opened.db;
  migrateDatabase(sqlite);
  leaseDir = await mkdtemp(join(await workflowArtifactsRoot(), "jait-orchestrator-lease-"));
};
const __jait_hook_1478 = async () => {
  sqlite.close();
  await rm(leaseDir, { recursive: true, force: true });
};
/*__jait_scope_open__*/{
await __jait_hook_1235();
try {
await (async()=>{

    const live = abortableExecutor();
    const owner = serviceAs(OWNER_PID, live.executor);
    __jait_capture(0, (owner.acquireOwnership()));
    const run = owner.createRun(USER, { title: "live", tasks: [task("A"), task("B", { dependsOn: ["A"] })] });
    await flush();
    __jait_capture(1, (live.started));

    const events: OwnershipEvent[] = [];
    const standby = serviceAs(STANDBY_PID, neverCalled, { onOwnership: (event) => events.push(event) });
    __jait_capture(2, (standby.acquireOwnership()));
    __jait_capture(3, (standby.isOwner()));
    __jait_thrown(4, () => standby.recoverAfterRestart(), (OrchestrationConflictError));
    __jait_thrown(5, () => standby.createRun(USER, { title: "refused", tasks: [task("X")] }), (OrchestrationConflictError));
    __jait_thrown(6, () => standby.cancelRun(USER, run.id), (OrchestrationConflictError));
    __jait_thrown(7, () => standby.resumeRun(USER, run.id), (OrchestrationConflictError));
    __jait_capture(8, (standby.takeOverIfFree()));
    await standby.close();

    const view = owner.getRun(USER, run.id);
    __jait_capture(9, (view));
    __jait_capture(10, (stateOf(view, "A")));
    __jait_capture(11, (live.started[0]!.signal.aborted));
    __jait_capture(12, (events));

    await owner.close();
  
})();

} finally {
await __jait_hook_1478();
}
}

break;
}
case "tailstatic_packages_gateway_src_services_orchestration_orchestrator_lease_test_ts_148_3": {


async function workflowArtifactsRoot(): Promise<string> {
  const root = resolve(__jait_original_dir, "../../../../../.jait/artifacts");
  await mkdir(root, { recursive: true });
  return root;
}
const USER = "user-1";
const OWNER_PID = 4001;
const STANDBY_PID = 4002;
let sqlite: SqliteDatabase;
let db: JaitDB;
let leaseDir: string;
const passingVerifier: VerificationRunner = { run: async () => ({ passed: true, detail: "ok" }) };
const neverCalled: TaskExecutor = {
  execute: async () => {
    throw new Error("a standby process must not dispatch");
  },
};
function gate(): VerificationGate {
  return { id: "check", label: "output exists", check: { kind: "artifact", path: "out/result.txt" } };
}
function task(id: string, extra: Record<string, unknown> = {}): Record<string, unknown> {
  return { id, title: `Task ${id}`, description: "", dependsOn: [], verification: [gate()], ...extra };
}
function report(input: TaskExecutionInput): Record<string, unknown> {
  return {
    taskId: input.taskId,
    attemptId: input.attemptId,
    status: "completed",
    summary: `${input.taskId} done`,
    changedFiles: [],
    artifacts: [],
    followUps: [],
  };
}
function stateOf(view: { tasks: Array<{ taskId: string; state: string }> }, taskId: string): string | undefined {
  return view.tasks.find((item) => item.taskId === taskId)?.state;
}
function flush(): Promise<void> {
  return new Promise((resolve) => setTimeout(resolve, 0));
}
function abortableExecutor() {
  const started: TaskExecutionInput[] = [];
  const executor: TaskExecutor = {
    execute: (input) =>
      new Promise((_resolve, reject) => {
        started.push(input);
        input.signal.addEventListener("abort", () => reject(input.signal.reason), { once: true });
      }),
  };
  return { executor, started };
}
const leaseFile = () => join(leaseDir, LEASE_FILE_NAME);
const aliveSet = (...alive: number[]) => (pid: number) => alive.includes(pid);
function serviceAs(pid: number, executor: TaskExecutor, options: {
  alive?: (pid: number) => boolean;
  onOwnership?: (event: OwnershipEvent) => void;
} = {}): OrchestrationService {
  return new OrchestrationService({
    db,
    executor,
    verifier: passingVerifier,
    workspaces: inertWorkspaces,
    isHalted: () => false,
    lease: new FileOrchestrationLease(leaseFile(), { pid, isAlive: options.alive ?? aliveSet(OWNER_PID) }),
    leaseRetryMs: 0,
    onOwnership: options.onOwnership,
  });
}
const __jait_hook_1235 = async () => {
  const opened = await openDatabase(":memory:");
  sqlite = opened.sqlite;
  db = opened.db;
  migrateDatabase(sqlite);
  leaseDir = await mkdtemp(join(await workflowArtifactsRoot(), "jait-orchestrator-lease-"));
};
const __jait_hook_1478 = async () => {
  sqlite.close();
  await rm(leaseDir, { recursive: true, force: true });
};
/*__jait_scope_open__*/{
await __jait_hook_1235();
try {
await (async()=>{

    const live = abortableExecutor();
    const owner = serviceAs(OWNER_PID, live.executor);
    owner.acquireOwnership();
    const run = owner.createRun(USER, { title: "handoff", tasks: [task("A")] });
    await flush();

    await owner.close();
    __jait_capture(0, (live.started[0]!.signal.aborted));
    __jait_capture(1, (existsSync(leaseFile())));

    const executed: TaskExecutionInput[] = [];
    const events: OwnershipEvent[] = [];
    const successor = serviceAs(STANDBY_PID, {
      execute: async (input) => {
        executed.push(input);
        return report(input);
      },
    }, { onOwnership: (event) => events.push(event) });
    __jait_capture(2, (successor.takeOverIfFree()));
    __jait_capture(3, (successor.isOwner()));

    const recovered = successor.getRun(USER, run.id);
    __jait_capture(4, (recovered));
    __jait_capture(5, (stateOf(recovered, "A")));
    __jait_capture(6, (events.at(-1)));
    await successor.settle();
    __jait_capture(7, (executed));

    successor.resumeRun(USER, run.id, [{ taskId: "A", decision: "retry", note: "workspace reviewed" }]);
    await successor.settle();
    __jait_capture(8, (executed.map((input) => input.taskId)));
    __jait_capture(9, (successor.getRun(USER, run.id).status));
    await successor.close();
  
})();

} finally {
await __jait_hook_1478();
}
}

break;
}
case "tailstatic_packages_gateway_src_services_orchestration_orchestrator_lease_test_ts_184_3": {


async function workflowArtifactsRoot(): Promise<string> {
  const root = resolve(__jait_original_dir, "../../../../../.jait/artifacts");
  await mkdir(root, { recursive: true });
  return root;
}
const USER = "user-1";
const OWNER_PID = 4001;
const STANDBY_PID = 4002;
let sqlite: SqliteDatabase;
let db: JaitDB;
let leaseDir: string;
const passingVerifier: VerificationRunner = { run: async () => ({ passed: true, detail: "ok" }) };
const neverCalled: TaskExecutor = {
  execute: async () => {
    throw new Error("a standby process must not dispatch");
  },
};
function gate(): VerificationGate {
  return { id: "check", label: "output exists", check: { kind: "artifact", path: "out/result.txt" } };
}
function task(id: string, extra: Record<string, unknown> = {}): Record<string, unknown> {
  return { id, title: `Task ${id}`, description: "", dependsOn: [], verification: [gate()], ...extra };
}
function report(input: TaskExecutionInput): Record<string, unknown> {
  return {
    taskId: input.taskId,
    attemptId: input.attemptId,
    status: "completed",
    summary: `${input.taskId} done`,
    changedFiles: [],
    artifacts: [],
    followUps: [],
  };
}
function stateOf(view: { tasks: Array<{ taskId: string; state: string }> }, taskId: string): string | undefined {
  return view.tasks.find((item) => item.taskId === taskId)?.state;
}
function flush(): Promise<void> {
  return new Promise((resolve) => setTimeout(resolve, 0));
}
function abortableExecutor() {
  const started: TaskExecutionInput[] = [];
  const executor: TaskExecutor = {
    execute: (input) =>
      new Promise((_resolve, reject) => {
        started.push(input);
        input.signal.addEventListener("abort", () => reject(input.signal.reason), { once: true });
      }),
  };
  return { executor, started };
}
const leaseFile = () => join(leaseDir, LEASE_FILE_NAME);
const aliveSet = (...alive: number[]) => (pid: number) => alive.includes(pid);
function serviceAs(pid: number, executor: TaskExecutor, options: {
  alive?: (pid: number) => boolean;
  onOwnership?: (event: OwnershipEvent) => void;
} = {}): OrchestrationService {
  return new OrchestrationService({
    db,
    executor,
    verifier: passingVerifier,
    workspaces: inertWorkspaces,
    isHalted: () => false,
    lease: new FileOrchestrationLease(leaseFile(), { pid, isAlive: options.alive ?? aliveSet(OWNER_PID) }),
    leaseRetryMs: 0,
    onOwnership: options.onOwnership,
  });
}
const __jait_hook_1235 = async () => {
  const opened = await openDatabase(":memory:");
  sqlite = opened.sqlite;
  db = opened.db;
  migrateDatabase(sqlite);
  leaseDir = await mkdtemp(join(await workflowArtifactsRoot(), "jait-orchestrator-lease-"));
};
const __jait_hook_1478 = async () => {
  sqlite.close();
  await rm(leaseDir, { recursive: true, force: true });
};
/*__jait_scope_open__*/{
await __jait_hook_1235();
try {
await (async()=>{

    const crashed = abortableExecutor();
    const owner = serviceAs(OWNER_PID, crashed.executor);
    owner.acquireOwnership();
    const run = owner.createRun(USER, { title: "crash", tasks: [task("A")] });
    await flush();
    __jait_capture(0, (crashed.started));

    // The owner process is gone: its pid no longer exists and it never closed.
    const events: OwnershipEvent[] = [];
    const successor = serviceAs(STANDBY_PID, neverCalled, {
      alive: aliveSet(),
      onOwnership: (event) => events.push(event),
    });
    __jait_capture(1, (successor.takeOverIfFree()));

    const view = successor.getRun(USER, run.id);
    __jait_capture(2, (view));
    __jait_capture(3, (stateOf(view, "A")));
    __jait_capture(4, (events));
    await successor.close();
  
})();

} finally {
await __jait_hook_1478();
}
}

break;
}
case "tailstatic_packages_gateway_src_services_orchestration_orchestrator_lease_test_ts_227_3": {


async function workflowArtifactsRoot(): Promise<string> {
  const root = resolve(__jait_original_dir, "../../../../../.jait/artifacts");
  await mkdir(root, { recursive: true });
  return root;
}
const USER = "user-1";
const OWNER_PID = 4001;
const STANDBY_PID = 4002;
let sqlite: SqliteDatabase;
let db: JaitDB;
let leaseDir: string;
const passingVerifier: VerificationRunner = { run: async () => ({ passed: true, detail: "ok" }) };
const neverCalled: TaskExecutor = {
  execute: async () => {
    throw new Error("a standby process must not dispatch");
  },
};
function gate(): VerificationGate {
  return { id: "check", label: "output exists", check: { kind: "artifact", path: "out/result.txt" } };
}
function task(id: string, extra: Record<string, unknown> = {}): Record<string, unknown> {
  return { id, title: `Task ${id}`, description: "", dependsOn: [], verification: [gate()], ...extra };
}
function report(input: TaskExecutionInput): Record<string, unknown> {
  return {
    taskId: input.taskId,
    attemptId: input.attemptId,
    status: "completed",
    summary: `${input.taskId} done`,
    changedFiles: [],
    artifacts: [],
    followUps: [],
  };
}
function stateOf(view: { tasks: Array<{ taskId: string; state: string }> }, taskId: string): string | undefined {
  return view.tasks.find((item) => item.taskId === taskId)?.state;
}
function flush(): Promise<void> {
  return new Promise((resolve) => setTimeout(resolve, 0));
}
function abortableExecutor() {
  const started: TaskExecutionInput[] = [];
  const executor: TaskExecutor = {
    execute: (input) =>
      new Promise((_resolve, reject) => {
        started.push(input);
        input.signal.addEventListener("abort", () => reject(input.signal.reason), { once: true });
      }),
  };
  return { executor, started };
}
const leaseFile = () => join(leaseDir, LEASE_FILE_NAME);
const aliveSet = (...alive: number[]) => (pid: number) => alive.includes(pid);
function serviceAs(pid: number, executor: TaskExecutor, options: {
  alive?: (pid: number) => boolean;
  onOwnership?: (event: OwnershipEvent) => void;
} = {}): OrchestrationService {
  return new OrchestrationService({
    db,
    executor,
    verifier: passingVerifier,
    workspaces: inertWorkspaces,
    isHalted: () => false,
    lease: new FileOrchestrationLease(leaseFile(), { pid, isAlive: options.alive ?? aliveSet(OWNER_PID) }),
    leaseRetryMs: 0,
    onOwnership: options.onOwnership,
  });
}
const __jait_hook_1235 = async () => {
  const opened = await openDatabase(":memory:");
  sqlite = opened.sqlite;
  db = opened.db;
  migrateDatabase(sqlite);
  leaseDir = await mkdtemp(join(await workflowArtifactsRoot(), "jait-orchestrator-lease-"));
};
const __jait_hook_1478 = async () => {
  sqlite.close();
  await rm(leaseDir, { recursive: true, force: true });
};
/*__jait_scope_open__*/{
await __jait_hook_1235();
try {
await (async()=>{

    const service = new OrchestrationService({ db, executor: neverCalled, workspaces: inertWorkspaces });

    __jait_capture(0, (service.isOwner()));
    __jait_capture(1, (service.acquireOwnership()));
    __jait_capture(2, (service.recoverAfterRestart()));
  
})();

} finally {
await __jait_hook_1478();
}
}

break;
}
default: throw new Error('unknown tailstatic fixture');
 }
 return __jait_observations;
}
