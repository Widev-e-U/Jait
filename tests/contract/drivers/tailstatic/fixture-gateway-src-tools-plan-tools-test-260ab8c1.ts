// Translated fixture from packages/gateway/src/tools/plan-tools.test.ts; expected literals are in tail_static.rs.
import { migrateDatabase, openDatabase } from "../../../../packages/gateway/src/db/index.js";
import { inertWorkspaces } from "../../../../packages/gateway/src/services/orchestration/inert-workspaces.js";
import { OrchestrationService } from "../../../../packages/gateway/src/services/orchestration/orchestrator.js";
import { PlanService } from "../../../../packages/gateway/src/services/plans.js";
import { RepositoryService } from "../../../../packages/gateway/src/services/repositories.js";
import type { ToolContext, ToolDefinition } from "../../../../packages/gateway/src/tools/contracts.js";
import { createPlanTools } from "../../../../packages/gateway/src/tools/plan-tools.js";
import { vi } from '../tailmock.ts';
import { createRequire as __jait_createRequire } from 'node:module';
import { observe as __jait_observe } from '../tailtransport.ts';
import { mkdir as __jait_mkdir } from 'node:fs/promises';
import { fileURLToPath as __jait_fileURLToPath } from 'node:url';
const __jait_original_url=new URL("../../../../packages/gateway/src/tools/plan-tools.test.ts",import.meta.url).href;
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
case "tailstatic_packages_gateway_src_tools_plan_tools_test_ts_38_3": {


const owner = "owner-1";
const root = "/work/project";
const gate = { id: "out", label: "Result exists", check: { kind: "artifact", path: "result.txt" } };
function contextFor(userId: string | undefined, projectRoot = root): ToolContext {
  return { userId, sessionId: "chat-1", actionId: "action-1", projectRoot, requestedBy: "agent" } as ToolContext;
}
/*__jait_scope_open__*/{
let database: Awaited<ReturnType<typeof openDatabase>>;
let plans: PlanService;
let repos: RepositoryService;
let repoId: string;
let onCreated: ReturnType<typeof vi.fn>;
let tool: ToolDefinition;
const __jait_hook_1138 = async () => {
    database = await openDatabase(":memory:");
    migrateDatabase(database.sqlite);
    plans = new PlanService(database.db);
    repos = new RepositoryService(database.db);
    repoId = repos.create({ userId: owner, name: "project", localPath: root }).id;
    onCreated = vi.fn();
    tool = createPlanTools({ planService: plans, repoService: repos, onCreated })[0]!;
  };
const __jait_hook_1542 = () => database.sqlite.close();
await __jait_hook_1138();
try {
await (async()=>{

    const result = await tool.execute({
      title: "Two steps",
      tasks: [
        { id: "A", title: "First", verification: [gate] },
        { id: "B", title: "Second", dependsOn: ["A"], resources: { writes: ["src"] }, verification: [gate] },
      ],
    }, contextFor(owner));
    __jait_capture(0, (result.ok));
    const { planId, order } = result.data as { planId: string; order: string[] };
    __jait_capture(1, (order));
    const stored = plans.getById(planId)!;
    __jait_capture(2, (stored), ({ userId: owner, repoId, status: "draft", title: "Two steps" }));
    __jait_capture(3, (stored.tasks.map((task) => task.status)));
    __jait_capture(4, (stored.tasks[1]));
    __jait_capture(5, (stored.tasks[0]));
    __jait_capture(6, (onCreated.mock.calls), ([stored]));

    await __jait_rejected(7, tool.execute({
      title: "Self-approved",
      tasks: [{ id: "A", title: "First", status: "approved", verification: [gate] }],
    }, contextFor(owner)));
    __jait_capture(8, (plans.listByUser(owner)));
  
})();

} finally {
await __jait_hook_1542();
}
}

break;
}
case "tailstatic_packages_gateway_src_tools_plan_tools_test_ts_63_3": {


const owner = "owner-1";
const root = "/work/project";
const gate = { id: "out", label: "Result exists", check: { kind: "artifact", path: "result.txt" } };
function contextFor(userId: string | undefined, projectRoot = root): ToolContext {
  return { userId, sessionId: "chat-1", actionId: "action-1", projectRoot, requestedBy: "agent" } as ToolContext;
}
/*__jait_scope_open__*/{
let database: Awaited<ReturnType<typeof openDatabase>>;
let plans: PlanService;
let repos: RepositoryService;
let repoId: string;
let onCreated: ReturnType<typeof vi.fn>;
let tool: ToolDefinition;
const __jait_hook_1138 = async () => {
    database = await openDatabase(":memory:");
    migrateDatabase(database.sqlite);
    plans = new PlanService(database.db);
    repos = new RepositoryService(database.db);
    repoId = repos.create({ userId: owner, name: "project", localPath: root }).id;
    onCreated = vi.fn();
    tool = createPlanTools({ planService: plans, repoService: repos, onCreated })[0]!;
  };
const __jait_hook_1542 = () => database.sqlite.close();
await __jait_hook_1138();
try {
await (async()=>{

    const result = await tool.execute({
      title: "Cycle",
      tasks: [
        { id: "A", title: "First", dependsOn: ["B"], verification: [gate] },
        { id: "B", title: "Second", dependsOn: ["A"], verification: [] },
      ],
    }, contextFor(owner));
    __jait_capture(0, (result.ok));
    const codes = (result.data as { issues: Array<{ code: string }> }).issues.map((issue) => issue.code);
    __jait_capture(1, (codes));
    __jait_capture(2, (plans.listByUser(owner)));
    __jait_capture(3, (onCreated.mock.calls));
  
})();

} finally {
await __jait_hook_1542();
}
}

break;
}
case "tailstatic_packages_gateway_src_tools_plan_tools_test_ts_78_3": {


const owner = "owner-1";
const root = "/work/project";
const gate = { id: "out", label: "Result exists", check: { kind: "artifact", path: "result.txt" } };
function contextFor(userId: string | undefined, projectRoot = root): ToolContext {
  return { userId, sessionId: "chat-1", actionId: "action-1", projectRoot, requestedBy: "agent" } as ToolContext;
}
/*__jait_scope_open__*/{
let database: Awaited<ReturnType<typeof openDatabase>>;
let plans: PlanService;
let repos: RepositoryService;
let repoId: string;
let onCreated: ReturnType<typeof vi.fn>;
let tool: ToolDefinition;
const __jait_hook_1138 = async () => {
    database = await openDatabase(":memory:");
    migrateDatabase(database.sqlite);
    plans = new PlanService(database.db);
    repos = new RepositoryService(database.db);
    repoId = repos.create({ userId: owner, name: "project", localPath: root }).id;
    onCreated = vi.fn();
    tool = createPlanTools({ planService: plans, repoService: repos, onCreated })[0]!;
  };
const __jait_hook_1542 = () => database.sqlite.close();
await __jait_hook_1138();
try {
await (async()=>{

    const foreign = repos.create({ userId: "someone-else", name: "theirs", localPath: "/work/theirs" }).id;
    const tasks = [{ id: "A", title: "First", verification: [gate] }];
    __jait_capture(0, (await tool.execute({ title: "P", repoId: foreign, tasks }, contextFor(owner))));
    __jait_capture(1, ((await tool.execute({ title: "P", tasks }, contextFor(owner, "/work/theirs"))).ok));
    await __jait_rejected(2, tool.execute({ title: "P", tasks }, contextFor(undefined)));
    __jait_capture(3, (plans.listByUser("someone-else")));
    __jait_capture(4, (plans.listByUser(owner)));
  
})();

} finally {
await __jait_hook_1542();
}
}

break;
}
case "tailstatic_packages_gateway_src_tools_plan_tools_test_ts_89_3": {


const owner = "owner-1";
const root = "/work/project";
const gate = { id: "out", label: "Result exists", check: { kind: "artifact", path: "result.txt" } };
function contextFor(userId: string | undefined, projectRoot = root): ToolContext {
  return { userId, sessionId: "chat-1", actionId: "action-1", projectRoot, requestedBy: "agent" } as ToolContext;
}
/*__jait_scope_open__*/{
let database: Awaited<ReturnType<typeof openDatabase>>;
let plans: PlanService;
let repos: RepositoryService;
let repoId: string;
let onCreated: ReturnType<typeof vi.fn>;
let tool: ToolDefinition;
const __jait_hook_1138 = async () => {
    database = await openDatabase(":memory:");
    migrateDatabase(database.sqlite);
    plans = new PlanService(database.db);
    repos = new RepositoryService(database.db);
    repoId = repos.create({ userId: owner, name: "project", localPath: root }).id;
    onCreated = vi.fn();
    tool = createPlanTools({ planService: plans, repoService: repos, onCreated })[0]!;
  };
const __jait_hook_1542 = () => database.sqlite.close();
await __jait_hook_1138();
try {
await (async()=>{

    const orchestration = new OrchestrationService({
      db: database.db,
      workspaces: inertWorkspaces,
      isHalted: () => false,
      executor: {
        execute: ({ signal }) => new Promise((_, reject) => {
          signal.addEventListener("abort", () => reject(signal.reason), { once: true });
        }),
      },
    });
    try {
      const result = await tool.execute({ title: "P", tasks: [{ id: "A", title: "First", verification: [gate] }] }, contextFor(owner));
      const { planId } = result.data as { planId: string };
      __jait_thrown(0, () => orchestration.createRun(owner, { planId }));

      const draft = plans.getById(planId)!;
      plans.update(planId, { tasks: draft.tasks.map((task) => ({ ...task, status: "approved" as const })) });
      __jait_capture(1, (orchestration.createRun(owner, { planId })), ({ planId }));
    } finally {
      orchestration.stopForUser(owner);
      await orchestration.settle();
    }
  
})();

} finally {
await __jait_hook_1542();
}
}

break;
}
default: throw new Error('unknown tailstatic fixture');
 }
 return __jait_observations;
}
