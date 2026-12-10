// Translated fixture from packages/gateway/src/services/orchestration/orchestrator-extensions.test.ts; expected literals are in tail_static.rs.
import type { ResolvedAgentWorker, VerificationCheck } from "@jait/shared/types";
import { type JaitDB, migrateDatabase, openDatabase } from "../../../../packages/gateway/src/db/connection.js";
import type { SqliteDatabase } from "../../../../packages/gateway/src/db/sqlite-shim.js";
import { inertWorkspaces } from "../../../../packages/gateway/src/services/orchestration/inert-workspaces.js";
import {
  OrchestrationConflictError,
  OrchestrationService,
  OrchestrationValidationError,
  type TaskExecutionInput,
  type TaskExecutor,
  type VerificationRunInput,
  type VerificationRunner,
  workflowSessionId,
} from "../../../../packages/gateway/src/services/orchestration/orchestrator.js";
import type { WorkspaceProvider } from "../../../../packages/gateway/src/services/orchestration/workspace.js";
import { vi } from '../tailmock.ts';
import { createRequire as __jait_createRequire } from 'node:module';
import { observe as __jait_observe } from '../tailtransport.ts';
import { mkdir as __jait_mkdir } from 'node:fs/promises';
import { fileURLToPath as __jait_fileURLToPath } from 'node:url';
const __jait_original_url=new URL("../../../../packages/gateway/src/services/orchestration/orchestrator-extensions.test.ts",import.meta.url).href;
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
case "tailstatic_packages_gateway_src_services_orchestration_orchestrator_extensions_test_ts_60_3": {


const USER = "user-1";
let sqlite: SqliteDatabase;
let db: JaitDB;
function gate(id: string, check: VerificationCheck, required = true) {
  return { id, label: id, required, check };
}
function task(id: string, extra: Record<string, unknown> = {}): Record<string, unknown> {
  return { id, title: `Task ${id}`, description: "", verification: [gate("exists", { kind: "artifact", path: "out.txt" })], ...extra };
}
function report(input: TaskExecutionInput): Record<string, unknown> {
  return { taskId: input.taskId, attemptId: input.attemptId, status: "completed", summary: `${input.taskId} done`, changedFiles: [], artifacts: [], followUps: [] };
}
const passing: VerificationRunner = { run: async () => ({ passed: true, detail: "ok" }) };
function service(options: Partial<ConstructorParameters<typeof OrchestrationService>[0]> & { executor?: TaskExecutor } = {}) {
  return new OrchestrationService({
    db,
    executor: options.executor ?? { execute: async (input) => report(input) },
    verifier: passing,
    workspaces: inertWorkspaces,
    worktreeSweepMs: 0,
    ...options,
  });
}
const __jait_hook_735 = async () => {
  const opened = await openDatabase(":memory:");
  sqlite = opened.sqlite;
  db = opened.db;
  migrateDatabase(sqlite);
};
const __jait_hook_885 = () => {
  vi.useRealTimers();
  sqlite.close();
};
/*__jait_scope_open__*/{
await __jait_hook_735();
try {
await (async()=>{

    const executed: string[] = [];
    const gates: VerificationRunInput[] = [];
    const orchestration = service({
      executor: { execute: async (input) => { executed.push(input.taskId); return report(input); } },
      verifier: { run: async (input) => { gates.push(input); return { passed: true, detail: "ok" }; } },
    });
    const run = orchestration.createRun(USER, {
      title: "combined check",
      tasks: [
        task("write", { resources: { writes: ["src"] } }),
        task("verify", {
          dependsOn: ["write"],
          worker: { kind: "none" },
          resources: { reads: ["."] },
          verification: [gate("suite", { kind: "command", command: "npm test" })],
        }),
      ],
    });
    await orchestration.settle();
    const view = orchestration.getRun(USER, run.id);
    __jait_capture(0, (view.status));
    __jait_capture(1, (executed));
    const check = gates.find((input) => input.taskId === "verify");
    __jait_capture(2, (check?.workspacePath));
    __jait_capture(3, (view.tasks.find((item) => item.taskId === "verify")));
  
})();

} finally {
await __jait_hook_885();
}
}

break;
}
case "tailstatic_packages_gateway_src_services_orchestration_orchestrator_extensions_test_ts_90_3": {


const USER = "user-1";
let sqlite: SqliteDatabase;
let db: JaitDB;
function gate(id: string, check: VerificationCheck, required = true) {
  return { id, label: id, required, check };
}
function task(id: string, extra: Record<string, unknown> = {}): Record<string, unknown> {
  return { id, title: `Task ${id}`, description: "", verification: [gate("exists", { kind: "artifact", path: "out.txt" })], ...extra };
}
function report(input: TaskExecutionInput): Record<string, unknown> {
  return { taskId: input.taskId, attemptId: input.attemptId, status: "completed", summary: `${input.taskId} done`, changedFiles: [], artifacts: [], followUps: [] };
}
const passing: VerificationRunner = { run: async () => ({ passed: true, detail: "ok" }) };
function service(options: Partial<ConstructorParameters<typeof OrchestrationService>[0]> & { executor?: TaskExecutor } = {}) {
  return new OrchestrationService({
    db,
    executor: options.executor ?? { execute: async (input) => report(input) },
    verifier: passing,
    workspaces: inertWorkspaces,
    worktreeSweepMs: 0,
    ...options,
  });
}
const __jait_hook_735 = async () => {
  const opened = await openDatabase(":memory:");
  sqlite = opened.sqlite;
  db = opened.db;
  migrateDatabase(sqlite);
};
const __jait_hook_885 = () => {
  vi.useRealTimers();
  sqlite.close();
};
/*__jait_scope_open__*/{
await __jait_hook_735();
try {
await (async()=>{

    const checks: string[] = [];
    let failDeterministic = true;
    const orchestration = service({
      verifier: {
        run: async (input) => {
          checks.push(input.check.kind);
          if (input.check.kind === "review") return { passed: true, detail: "reviewer passed" };
          return { passed: !failDeterministic, detail: failDeterministic ? "missing" : "ok" };
        },
      },
    });
    const verification = [
      gate("review", { kind: "review", criteria: "Answers the question" }),
      gate("exists", { kind: "artifact", path: "out.txt" }),
    ];
    const failing = orchestration.createRun(USER, { title: "fails first", tasks: [task("A", { resources: {}, maxAttempts: 1, verification })] });
    await orchestration.settle();
    __jait_capture(0, (checks));
    const outcomes = orchestration.getRun(USER, failing.id).tasks[0]?.verification ?? [];
    __jait_capture(1, (outcomes.find((outcome) => outcome.gateId === "review")));

    checks.length = 0;
    failDeterministic = false;
    const passingRun = orchestration.createRun(USER, { title: "passes", tasks: [task("A", { resources: {}, verification })] });
    await orchestration.settle();
    __jait_capture(2, (checks));
    __jait_capture(3, (orchestration.getRun(USER, passingRun.id).status));
  
})();

} finally {
await __jait_hook_885();
}
}

break;
}
case "tailstatic_packages_gateway_src_services_orchestration_orchestrator_extensions_test_ts_120_3": {


const USER = "user-1";
let sqlite: SqliteDatabase;
let db: JaitDB;
function gate(id: string, check: VerificationCheck, required = true) {
  return { id, label: id, required, check };
}
function task(id: string, extra: Record<string, unknown> = {}): Record<string, unknown> {
  return { id, title: `Task ${id}`, description: "", verification: [gate("exists", { kind: "artifact", path: "out.txt" })], ...extra };
}
function report(input: TaskExecutionInput): Record<string, unknown> {
  return { taskId: input.taskId, attemptId: input.attemptId, status: "completed", summary: `${input.taskId} done`, changedFiles: [], artifacts: [], followUps: [] };
}
const passing: VerificationRunner = { run: async () => ({ passed: true, detail: "ok" }) };
function service(options: Partial<ConstructorParameters<typeof OrchestrationService>[0]> & { executor?: TaskExecutor } = {}) {
  return new OrchestrationService({
    db,
    executor: options.executor ?? { execute: async (input) => report(input) },
    verifier: passing,
    workspaces: inertWorkspaces,
    worktreeSweepMs: 0,
    ...options,
  });
}
const __jait_hook_735 = async () => {
  const opened = await openDatabase(":memory:");
  sqlite = opened.sqlite;
  db = opened.db;
  migrateDatabase(sqlite);
};
const __jait_hook_885 = () => {
  vi.useRealTimers();
  sqlite.close();
};
/*__jait_scope_open__*/{
await __jait_hook_735();
try {
await (async()=>{

    let reviewInput: VerificationRunInput | undefined;
    const orchestration = service({
      verifier: { run: async (input) => { if (input.check.kind === "review") reviewInput = input; return { passed: true, detail: "ok" }; } },
    });
    orchestration.createRun(USER, {
      title: "review input",
      tasks: [task("A", { title: "Write the summary", resources: {}, verification: [gate("r", { kind: "review", criteria: "Is concise" })] })],
    });
    await orchestration.settle();
    __jait_capture(0, (reviewInput?.task));
    __jait_capture(1, (reviewInput?.report));
  
})();

} finally {
await __jait_hook_885();
}
}

break;
}
case "tailstatic_packages_gateway_src_services_orchestration_orchestrator_extensions_test_ts_141_3": {


const USER = "user-1";
let sqlite: SqliteDatabase;
let db: JaitDB;
function gate(id: string, check: VerificationCheck, required = true) {
  return { id, label: id, required, check };
}
function task(id: string, extra: Record<string, unknown> = {}): Record<string, unknown> {
  return { id, title: `Task ${id}`, description: "", verification: [gate("exists", { kind: "artifact", path: "out.txt" })], ...extra };
}
function report(input: TaskExecutionInput): Record<string, unknown> {
  return { taskId: input.taskId, attemptId: input.attemptId, status: "completed", summary: `${input.taskId} done`, changedFiles: [], artifacts: [], followUps: [] };
}
const passing: VerificationRunner = { run: async () => ({ passed: true, detail: "ok" }) };
function service(options: Partial<ConstructorParameters<typeof OrchestrationService>[0]> & { executor?: TaskExecutor } = {}) {
  return new OrchestrationService({
    db,
    executor: options.executor ?? { execute: async (input) => report(input) },
    verifier: passing,
    workspaces: inertWorkspaces,
    worktreeSweepMs: 0,
    ...options,
  });
}
const __jait_hook_735 = async () => {
  const opened = await openDatabase(":memory:");
  sqlite = opened.sqlite;
  db = opened.db;
  migrateDatabase(sqlite);
};
const __jait_hook_885 = () => {
  vi.useRealTimers();
  sqlite.close();
};
/*__jait_scope_open__*/{
const agent: ResolvedAgentWorker = {
    kind: "agent", agentId: "agent-1", name: "Rita", role: "Researcher", persona: "Cites everything.",
    allowedTools: ["web.search", "file.read"], base: { kind: "jait", model: "gemma4:e4b" },
  };
await __jait_hook_735();
try {
await (async()=>{

    const inputs: TaskExecutionInput[] = [];
    const resolveAgent = vi.fn(() => agent);
    const orchestration = service({
      resolveAgent,
      executor: { execute: async (input) => { inputs.push(input); return report(input); } },
    });
    const run = orchestration.createRun(USER, {
      title: "agent run",
      tasks: [task("A", { worker: { kind: "agent", agentId: "agent-1" }, resources: {}, tools: ["web.search", "web.fetch"] })],
    });
    await orchestration.settle();
    __jait_capture(0, (resolveAgent.mock.calls), ([USER,"agent-1"]));
    __jait_capture(1, (inputs[0]?.worker));
    __jait_capture(2, (inputs[0]?.agent), (agent));
    __jait_capture(3, (inputs[0]?.tools));
    __jait_capture(4, (orchestration.getRun(USER, run.id).tasks[0]));
    // Later profile edits do not reach a stored run.
    resolveAgent.mockReturnValue({ ...agent, name: "Changed" });
    __jait_capture(5, (orchestration.getRun(USER, run.id).tasks[0]?.workerLabel));
  
})();

} finally {
await __jait_hook_885();
}
}

break;
}
case "tailstatic_packages_gateway_src_services_orchestration_orchestrator_extensions_test_ts_163_3": {


const USER = "user-1";
let sqlite: SqliteDatabase;
let db: JaitDB;
function gate(id: string, check: VerificationCheck, required = true) {
  return { id, label: id, required, check };
}
function task(id: string, extra: Record<string, unknown> = {}): Record<string, unknown> {
  return { id, title: `Task ${id}`, description: "", verification: [gate("exists", { kind: "artifact", path: "out.txt" })], ...extra };
}
function report(input: TaskExecutionInput): Record<string, unknown> {
  return { taskId: input.taskId, attemptId: input.attemptId, status: "completed", summary: `${input.taskId} done`, changedFiles: [], artifacts: [], followUps: [] };
}
const passing: VerificationRunner = { run: async () => ({ passed: true, detail: "ok" }) };
function service(options: Partial<ConstructorParameters<typeof OrchestrationService>[0]> & { executor?: TaskExecutor } = {}) {
  return new OrchestrationService({
    db,
    executor: options.executor ?? { execute: async (input) => report(input) },
    verifier: passing,
    workspaces: inertWorkspaces,
    worktreeSweepMs: 0,
    ...options,
  });
}
const __jait_hook_735 = async () => {
  const opened = await openDatabase(":memory:");
  sqlite = opened.sqlite;
  db = opened.db;
  migrateDatabase(sqlite);
};
const __jait_hook_885 = () => {
  vi.useRealTimers();
  sqlite.close();
};
/*__jait_scope_open__*/{
const agent: ResolvedAgentWorker = {
    kind: "agent", agentId: "agent-1", name: "Rita", role: "Researcher", persona: "Cites everything.",
    allowedTools: ["web.search", "file.read"], base: { kind: "jait", model: "gemma4:e4b" },
  };
await __jait_hook_735();
try {
await (async()=>{

    const paused = service({ resolveAgent: () => "Rita is paused; resume the agent before running the plan" });
    const tasks = [task("A", { worker: { kind: "agent", agentId: "agent-1" }, resources: {} })];
    __jait_thrown(0, () => paused.createRun(USER, { title: "paused", tasks }), (OrchestrationValidationError));
    __jait_thrown(1, () => paused.createRun(USER, { title: "paused", tasks }));
    __jait_thrown(2, () => service().createRun(USER, { title: "unbound", tasks }));
  
})();

} finally {
await __jait_hook_885();
}
}

break;
}
case "tailstatic_packages_gateway_src_services_orchestration_orchestrator_extensions_test_ts_171_3": {


const USER = "user-1";
let sqlite: SqliteDatabase;
let db: JaitDB;
function gate(id: string, check: VerificationCheck, required = true) {
  return { id, label: id, required, check };
}
function task(id: string, extra: Record<string, unknown> = {}): Record<string, unknown> {
  return { id, title: `Task ${id}`, description: "", verification: [gate("exists", { kind: "artifact", path: "out.txt" })], ...extra };
}
function report(input: TaskExecutionInput): Record<string, unknown> {
  return { taskId: input.taskId, attemptId: input.attemptId, status: "completed", summary: `${input.taskId} done`, changedFiles: [], artifacts: [], followUps: [] };
}
const passing: VerificationRunner = { run: async () => ({ passed: true, detail: "ok" }) };
function service(options: Partial<ConstructorParameters<typeof OrchestrationService>[0]> & { executor?: TaskExecutor } = {}) {
  return new OrchestrationService({
    db,
    executor: options.executor ?? { execute: async (input) => report(input) },
    verifier: passing,
    workspaces: inertWorkspaces,
    worktreeSweepMs: 0,
    ...options,
  });
}
const __jait_hook_735 = async () => {
  const opened = await openDatabase(":memory:");
  sqlite = opened.sqlite;
  db = opened.db;
  migrateDatabase(sqlite);
};
const __jait_hook_885 = () => {
  vi.useRealTimers();
  sqlite.close();
};
/*__jait_scope_open__*/{
const agent: ResolvedAgentWorker = {
    kind: "agent", agentId: "agent-1", name: "Rita", role: "Researcher", persona: "Cites everything.",
    allowedTools: ["web.search", "file.read"], base: { kind: "jait", model: "gemma4:e4b" },
  };
await __jait_hook_735();
try {
await (async()=>{

    const acp = service({ resolveAgent: () => ({ ...agent, base: { kind: "acp", providerId: "claude-code" } }) });
    __jait_thrown(0, () => acp.createRun(USER, { title: "acp", tasks: [task("A", { worker: { kind: "agent", agentId: "agent-1" }, resources: {} })] }));
  
})();

} finally {
await __jait_hook_885();
}
}

break;
}
case "tailstatic_packages_gateway_src_services_orchestration_orchestrator_extensions_test_ts_179_3": {


const USER = "user-1";
let sqlite: SqliteDatabase;
let db: JaitDB;
function gate(id: string, check: VerificationCheck, required = true) {
  return { id, label: id, required, check };
}
function task(id: string, extra: Record<string, unknown> = {}): Record<string, unknown> {
  return { id, title: `Task ${id}`, description: "", verification: [gate("exists", { kind: "artifact", path: "out.txt" })], ...extra };
}
function report(input: TaskExecutionInput): Record<string, unknown> {
  return { taskId: input.taskId, attemptId: input.attemptId, status: "completed", summary: `${input.taskId} done`, changedFiles: [], artifacts: [], followUps: [] };
}
const passing: VerificationRunner = { run: async () => ({ passed: true, detail: "ok" }) };
function service(options: Partial<ConstructorParameters<typeof OrchestrationService>[0]> & { executor?: TaskExecutor } = {}) {
  return new OrchestrationService({
    db,
    executor: options.executor ?? { execute: async (input) => report(input) },
    verifier: passing,
    workspaces: inertWorkspaces,
    worktreeSweepMs: 0,
    ...options,
  });
}
const __jait_hook_735 = async () => {
  const opened = await openDatabase(":memory:");
  sqlite = opened.sqlite;
  db = opened.db;
  migrateDatabase(sqlite);
};
const __jait_hook_885 = () => {
  vi.useRealTimers();
  sqlite.close();
};
/*__jait_scope_open__*/{
await __jait_hook_735();
try {
await (async()=>{

    const inputs: TaskExecutionInput[] = [];
    const orchestration = service({
      workspaces: { ...inertWorkspaces, repositoryRoot: () => "/repo" },
      executor: { execute: async (input) => { inputs.push(input); return report(input); } },
    });
    const run = orchestration.createRun(USER, {
      title: "tools",
      originSessionId: "chat-42",
      tasks: [task("A", { resources: { writes: ["src"] }, tools: ["file.read", "file.write", "terminal.run", "codegraph.query"] })],
    });
    await orchestration.settle();
    __jait_capture(0, (inputs[0]));
    const view = orchestration.getRun(USER, run.id);
    __jait_capture(1, (view.originSessionId));
    __jait_capture(2, (view.integrationBranch), (`jait/wf/${run.id}/integration`));
    __jait_capture(3, (orchestration.originSessionOfWorkflowSession(workflowSessionId(run.id))));
    __jait_captureType(4, (orchestration.originSessionOfWorkflowSession("chat-42")));
  
})();

} finally {
await __jait_hook_885();
}
}

break;
}
case "tailstatic_packages_gateway_src_services_orchestration_orchestrator_extensions_test_ts_201_3": {


const USER = "user-1";
let sqlite: SqliteDatabase;
let db: JaitDB;
function gate(id: string, check: VerificationCheck, required = true) {
  return { id, label: id, required, check };
}
function task(id: string, extra: Record<string, unknown> = {}): Record<string, unknown> {
  return { id, title: `Task ${id}`, description: "", verification: [gate("exists", { kind: "artifact", path: "out.txt" })], ...extra };
}
function report(input: TaskExecutionInput): Record<string, unknown> {
  return { taskId: input.taskId, attemptId: input.attemptId, status: "completed", summary: `${input.taskId} done`, changedFiles: [], artifacts: [], followUps: [] };
}
const passing: VerificationRunner = { run: async () => ({ passed: true, detail: "ok" }) };
function service(options: Partial<ConstructorParameters<typeof OrchestrationService>[0]> & { executor?: TaskExecutor } = {}) {
  return new OrchestrationService({
    db,
    executor: options.executor ?? { execute: async (input) => report(input) },
    verifier: passing,
    workspaces: inertWorkspaces,
    worktreeSweepMs: 0,
    ...options,
  });
}
const __jait_hook_735 = async () => {
  const opened = await openDatabase(":memory:");
  sqlite = opened.sqlite;
  db = opened.db;
  migrateDatabase(sqlite);
};
const __jait_hook_885 = () => {
  vi.useRealTimers();
  sqlite.close();
};
/*__jait_scope_open__*/{
await __jait_hook_735();
try {
await (async()=>{

    vi.useFakeTimers();
    let available = false;
    const execute = vi.fn(async (input: TaskExecutionInput) => report(input));
    const orchestration = service({ executor: { execute }, providerAvailable: () => available });
    const run = orchestration.createRun(USER, { title: "quota", tasks: [task("A", { resources: {} })] });
    await vi.advanceTimersByTimeAsync(1_000);
    __jait_capture(0, (execute.mock.calls));
    __jait_capture(1, (orchestration.getRun(USER, run.id).tasks[0]?.state));
    available = true;
    await vi.advanceTimersByTimeAsync(61_000);
    vi.useRealTimers();
    await orchestration.settle();
    __jait_capture(2, (execute.mock.calls));
    __jait_capture(3, (orchestration.getRun(USER, run.id).status));
  
})();

} finally {
await __jait_hook_885();
}
}

break;
}
case "tailstatic_packages_gateway_src_services_orchestration_orchestrator_extensions_test_ts_218_3": {


const USER = "user-1";
let sqlite: SqliteDatabase;
let db: JaitDB;
function gate(id: string, check: VerificationCheck, required = true) {
  return { id, label: id, required, check };
}
function task(id: string, extra: Record<string, unknown> = {}): Record<string, unknown> {
  return { id, title: `Task ${id}`, description: "", verification: [gate("exists", { kind: "artifact", path: "out.txt" })], ...extra };
}
function report(input: TaskExecutionInput): Record<string, unknown> {
  return { taskId: input.taskId, attemptId: input.attemptId, status: "completed", summary: `${input.taskId} done`, changedFiles: [], artifacts: [], followUps: [] };
}
const passing: VerificationRunner = { run: async () => ({ passed: true, detail: "ok" }) };
function service(options: Partial<ConstructorParameters<typeof OrchestrationService>[0]> & { executor?: TaskExecutor } = {}) {
  return new OrchestrationService({
    db,
    executor: options.executor ?? { execute: async (input) => report(input) },
    verifier: passing,
    workspaces: inertWorkspaces,
    worktreeSweepMs: 0,
    ...options,
  });
}
const __jait_hook_735 = async () => {
  const opened = await openDatabase(":memory:");
  sqlite = opened.sqlite;
  db = opened.db;
  migrateDatabase(sqlite);
};
const __jait_hook_885 = () => {
  vi.useRealTimers();
  sqlite.close();
};
/*__jait_scope_open__*/{
await __jait_hook_735();
try {
await (async()=>{

    const orchestration = service({ providerAvailable: () => false });
    const run = orchestration.createRun(USER, { title: "checks", tasks: [task("A", { worker: { kind: "none" }, resources: {} })] });
    await orchestration.settle();
    __jait_capture(0, (orchestration.getRun(USER, run.id).status));
  
})();

} finally {
await __jait_hook_885();
}
}

break;
}
case "tailstatic_packages_gateway_src_services_orchestration_orchestrator_extensions_test_ts_234_3": {


const USER = "user-1";
let sqlite: SqliteDatabase;
let db: JaitDB;
function gate(id: string, check: VerificationCheck, required = true) {
  return { id, label: id, required, check };
}
function task(id: string, extra: Record<string, unknown> = {}): Record<string, unknown> {
  return { id, title: `Task ${id}`, description: "", verification: [gate("exists", { kind: "artifact", path: "out.txt" })], ...extra };
}
function report(input: TaskExecutionInput): Record<string, unknown> {
  return { taskId: input.taskId, attemptId: input.attemptId, status: "completed", summary: `${input.taskId} done`, changedFiles: [], artifacts: [], followUps: [] };
}
const passing: VerificationRunner = { run: async () => ({ passed: true, detail: "ok" }) };
function service(options: Partial<ConstructorParameters<typeof OrchestrationService>[0]> & { executor?: TaskExecutor } = {}) {
  return new OrchestrationService({
    db,
    executor: options.executor ?? { execute: async (input) => report(input) },
    verifier: passing,
    workspaces: inertWorkspaces,
    worktreeSweepMs: 0,
    ...options,
  });
}
const __jait_hook_735 = async () => {
  const opened = await openDatabase(":memory:");
  sqlite = opened.sqlite;
  db = opened.db;
  migrateDatabase(sqlite);
};
const __jait_hook_885 = () => {
  vi.useRealTimers();
  sqlite.close();
};
/*__jait_scope_open__*/{
function withGit(overrides: Partial<WorkspaceProvider> = {}) {
    const apply = vi.fn(async () => ({ branch: "b", targetBranch: "main", merged: true, head: "abc" }));
    const cleanup = vi.fn(async () => ({ removed: ["/w/t"], kept: [], deletedBranches: [] }));
    const workspaces: WorkspaceProvider = { ...inertWorkspaces, apply, cleanup, ...overrides };
    return { apply, cleanup, workspaces };
  }
await __jait_hook_735();
try {
await (async()=>{

    const { apply, cleanup, workspaces } = withGit();
    let block!: () => void;
    const orchestration = service({
      workspaces,
      executor: { execute: (input) => new Promise((resolve) => { block = () => resolve(report(input)); }) },
    });
    const run = orchestration.createRun(USER, { title: "apply", tasks: [task("A", { resources: { writes: ["src"] } })] });
    await vi.waitFor(() => __jait_captureType(0, (block)));
    await __jait_rejected(1, orchestration.applyRun(USER, run.id), (OrchestrationConflictError));
    block();
    await orchestration.settle();
    await __jait_captureResolved(2, (orchestration.applyRun(USER, run.id)));
    __jait_capture(3, (apply.mock.calls), ([{ userId: USER, repoId: null, runId: run.id }]));
    __jait_capture(4, (cleanup.mock.calls), ([{ userId: USER, repoId: null, runId: run.id },{ deleteMergedBranches: false }]));
    await __jait_rejected(5, orchestration.applyRun("someone-else", run.id));

    const failing = service({ workspaces, verifier: { run: async () => ({ passed: false, detail: "no" }) } });
    const failed = failing.createRun(USER, { title: "fails", tasks: [task("A", { resources: { writes: ["src"] }, maxAttempts: 1 })] });
    await failing.settle();
    await __jait_rejected(6, failing.applyRun(USER, failed.id));
    await __jait_captureResolved(7, (failing.applyRun(USER, failed.id, { allowPartial: true, cleanup: false })));
  
})();

} finally {
await __jait_hook_885();
}
}

break;
}
case "tailstatic_packages_gateway_src_services_orchestration_orchestrator_extensions_test_ts_258_3": {


const USER = "user-1";
let sqlite: SqliteDatabase;
let db: JaitDB;
function gate(id: string, check: VerificationCheck, required = true) {
  return { id, label: id, required, check };
}
function task(id: string, extra: Record<string, unknown> = {}): Record<string, unknown> {
  return { id, title: `Task ${id}`, description: "", verification: [gate("exists", { kind: "artifact", path: "out.txt" })], ...extra };
}
function report(input: TaskExecutionInput): Record<string, unknown> {
  return { taskId: input.taskId, attemptId: input.attemptId, status: "completed", summary: `${input.taskId} done`, changedFiles: [], artifacts: [], followUps: [] };
}
const passing: VerificationRunner = { run: async () => ({ passed: true, detail: "ok" }) };
function service(options: Partial<ConstructorParameters<typeof OrchestrationService>[0]> & { executor?: TaskExecutor } = {}) {
  return new OrchestrationService({
    db,
    executor: options.executor ?? { execute: async (input) => report(input) },
    verifier: passing,
    workspaces: inertWorkspaces,
    worktreeSweepMs: 0,
    ...options,
  });
}
const __jait_hook_735 = async () => {
  const opened = await openDatabase(":memory:");
  sqlite = opened.sqlite;
  db = opened.db;
  migrateDatabase(sqlite);
};
const __jait_hook_885 = () => {
  vi.useRealTimers();
  sqlite.close();
};
/*__jait_scope_open__*/{
function withGit(overrides: Partial<WorkspaceProvider> = {}) {
    const apply = vi.fn(async () => ({ branch: "b", targetBranch: "main", merged: true, head: "abc" }));
    const cleanup = vi.fn(async () => ({ removed: ["/w/t"], kept: [], deletedBranches: [] }));
    const workspaces: WorkspaceProvider = { ...inertWorkspaces, apply, cleanup, ...overrides };
    return { apply, cleanup, workspaces };
  }
await __jait_hook_735();
try {
await (async()=>{

    const { cleanup, workspaces } = withGit();
    let now = new Date("2026-11-01T00:00:00Z");
    const orchestration = service({ workspaces, now: () => now, worktreeRetentionDays: 14 });
    const run = orchestration.createRun(USER, { title: "old", tasks: [task("A", { resources: { writes: ["src"] } })] });
    await orchestration.settle();
    __jait_capture(0, (orchestration.getRun(USER, run.id).status));
    await __jait_captureResolved(1, (orchestration.sweepWorktrees()));
    __jait_capture(2, (cleanup.mock.calls));
    now = new Date("2026-11-20T00:00:00Z");
    await __jait_captureResolved(3, (orchestration.sweepWorktrees()));
    __jait_capture(4, (cleanup.mock.calls), ([{ userId: USER, repoId: null, runId: run.id },{ deleteMergedBranches: false }]));
  
})();

} finally {
await __jait_hook_885();
}
}

break;
}
default: throw new Error('unknown tailstatic fixture');
 }
 return __jait_observations;
}
