// Translated fixture from packages/gateway/src/tools/plan-run-tools.test.ts; expected literals are in tail_static.rs.
import type { OrchestrationService } from "../../../../packages/gateway/src/services/orchestration/orchestrator.js";
import type { ToolContext, ToolDefinition } from "../../../../packages/gateway/src/tools/contracts.js";
import { createPlanRunTools } from "../../../../packages/gateway/src/tools/plan-run-tools.js";
import { vi } from '../tailmock.ts';
import { createRequire as __jait_createRequire } from 'node:module';
import { observe as __jait_observe } from '../tailtransport.ts';
import { mkdir as __jait_mkdir } from 'node:fs/promises';
import { fileURLToPath as __jait_fileURLToPath } from 'node:url';
const __jait_original_url=new URL("../../../../packages/gateway/src/tools/plan-run-tools.test.ts",import.meta.url).href;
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
case "tailstatic_packages_gateway_src_tools_plan_run_tools_test_ts_15_3": {


const context = { userId: "owner-1", sessionId: "chat-1", actionId: "action-1" } as unknown as ToolContext;
function toolNamed(service: Partial<Record<keyof OrchestrationService, unknown>>, name: string): ToolDefinition {
  const found = createPlanRunTools(service as unknown as OrchestrationService).find((item) => item.name === name);
  if (!found) throw new Error(`missing tool ${name}`);
  return found;
}
/*__jait_scope_open__*/{

try {
await (async()=>{

    const tools = createPlanRunTools({} as unknown as OrchestrationService);
    __jait_capture(0, (tools.map((item) => item.name)));
    __jait_capture(1, (tools.every((item) => item.category === "agent" && item.source === "builtin")));
  
})();

} finally {

}
}

break;
}
case "tailstatic_packages_gateway_src_tools_plan_run_tools_test_ts_32_3": {


const context = { userId: "owner-1", sessionId: "chat-1", actionId: "action-1" } as unknown as ToolContext;
function toolNamed(service: Partial<Record<keyof OrchestrationService, unknown>>, name: string): ToolDefinition {
  const found = createPlanRunTools(service as unknown as OrchestrationService).find((item) => item.name === name);
  if (!found) throw new Error(`missing tool ${name}`);
  return found;
}
/*__jait_scope_open__*/{

try {
await (async()=>{

    const createRun = vi.fn(() => ({ id: "run-1" }));
    const result = await toolNamed({ createRun }, "plan.run.start").execute(
      { planId: "plan-1", maxWorkers: 3 },
      context,
    );
    // The starting chat is recorded, so worker approvals are mirrored there.
    __jait_capture(0, (createRun.mock.calls));
    __jait_capture(1, (result));
  
})();

} finally {

}
}

break;
}
case "tailstatic_packages_gateway_src_tools_plan_run_tools_test_ts_43_3": {


const context = { userId: "owner-1", sessionId: "chat-1", actionId: "action-1" } as unknown as ToolContext;
function toolNamed(service: Partial<Record<keyof OrchestrationService, unknown>>, name: string): ToolDefinition {
  const found = createPlanRunTools(service as unknown as OrchestrationService).find((item) => item.name === name);
  if (!found) throw new Error(`missing tool ${name}`);
  return found;
}
/*__jait_scope_open__*/{

try {
await (async()=>{

    const applyRun = vi.fn(async () => ({ runId: "run-1", merged: true }));
    const getIntegration = vi.fn(async () => ({ runId: "run-1", applied: false }));
    const cleanupRun = vi.fn(async () => ({ removed: ["w"], kept: [], deletedBranches: [] }));
    await __jait_captureResolved(0, (toolNamed({ applyRun }, "plan.run.apply").execute({ runId: "run-1", allowPartial: true }, context)));
    __jait_capture(1, (applyRun.mock.calls));
    await toolNamed({ getIntegration }, "plan.run.integration").execute({ runId: "run-1" }, context);
    __jait_capture(2, (getIntegration.mock.calls));
    await toolNamed({ cleanupRun }, "plan.run.cleanup").execute({ runId: "run-1", deleteMergedBranches: true }, context);
    __jait_capture(3, (cleanupRun.mock.calls));
    const refused = vi.fn(async () => { throw new Error("run is running; apply it once it has finished"); });
    await __jait_captureResolved(4, (toolNamed({ applyRun: refused }, "plan.run.apply").execute({ runId: "run-1" }, context)));
  
})();

} finally {

}
}

break;
}
case "tailstatic_packages_gateway_src_tools_plan_run_tools_test_ts_59_3": {


const context = { userId: "owner-1", sessionId: "chat-1", actionId: "action-1" } as unknown as ToolContext;
function toolNamed(service: Partial<Record<keyof OrchestrationService, unknown>>, name: string): ToolDefinition {
  const found = createPlanRunTools(service as unknown as OrchestrationService).find((item) => item.name === name);
  if (!found) throw new Error(`missing tool ${name}`);
  return found;
}
/*__jait_scope_open__*/{

try {
await (async()=>{

    const result = await toolNamed({}, "plan.template.list").execute({}, context);
    const ids = (result.data as Array<{ id: string }>).map((template) => template.id);
    __jait_capture(0, (ids));
  
})();

} finally {

}
}

break;
}
case "tailstatic_packages_gateway_src_tools_plan_run_tools_test_ts_65_3": {


const context = { userId: "owner-1", sessionId: "chat-1", actionId: "action-1" } as unknown as ToolContext;
function toolNamed(service: Partial<Record<keyof OrchestrationService, unknown>>, name: string): ToolDefinition {
  const found = createPlanRunTools(service as unknown as OrchestrationService).find((item) => item.name === name);
  if (!found) throw new Error(`missing tool ${name}`);
  return found;
}
/*__jait_scope_open__*/{

try {
await (async()=>{

    const getRun = vi.fn(() => { throw new Error("run not found"); });
    const result = await toolNamed({ getRun }, "plan.run.status").execute({ runId: "run-x" }, context);
    __jait_capture(0, (getRun.mock.calls));
    __jait_capture(1, (result));
  
})();

} finally {

}
}

break;
}
case "tailstatic_packages_gateway_src_tools_plan_run_tools_test_ts_72_3": {


const context = { userId: "owner-1", sessionId: "chat-1", actionId: "action-1" } as unknown as ToolContext;
function toolNamed(service: Partial<Record<keyof OrchestrationService, unknown>>, name: string): ToolDefinition {
  const found = createPlanRunTools(service as unknown as OrchestrationService).find((item) => item.name === name);
  if (!found) throw new Error(`missing tool ${name}`);
  return found;
}
/*__jait_scope_open__*/{

try {
await (async()=>{

    const createRun = vi.fn();
    await __jait_rejected(0, toolNamed({ createRun }, "plan.run.start").execute({ planId: "plan-1", maxWorkers: 99 }, context));
    __jait_capture(1, (createRun.mock.calls));
  
})();

} finally {

}
}

break;
}
case "tailstatic_packages_gateway_src_tools_plan_run_tools_test_ts_80_3": {


const context = { userId: "owner-1", sessionId: "chat-1", actionId: "action-1" } as unknown as ToolContext;
function toolNamed(service: Partial<Record<keyof OrchestrationService, unknown>>, name: string): ToolDefinition {
  const found = createPlanRunTools(service as unknown as OrchestrationService).find((item) => item.name === name);
  if (!found) throw new Error(`missing tool ${name}`);
  return found;
}
/*__jait_scope_open__*/{

try {
await (async()=>{

    const resumeRun = vi.fn(() => ({ id: "run-1" }));
    await toolNamed({ resumeRun }, "plan.run.resume").execute(
      { runId: "run-1", decisions: [{ taskId: "A", decision: "retry", note: "checked the worktree" }] },
      context,
    );
    __jait_capture(0, (resumeRun.mock.calls));
    await __jait_rejected(1, toolNamed({ resumeRun }, "plan.run.resume").execute({ runId: "run-1", decisions: [{ taskId: "A", decision: "retry" }] }, context));
  
})();

} finally {

}
}

break;
}
case "tailstatic_packages_gateway_src_tools_plan_run_tools_test_ts_94_3": {


const context = { userId: "owner-1", sessionId: "chat-1", actionId: "action-1" } as unknown as ToolContext;
function toolNamed(service: Partial<Record<keyof OrchestrationService, unknown>>, name: string): ToolDefinition {
  const found = createPlanRunTools(service as unknown as OrchestrationService).find((item) => item.name === name);
  if (!found) throw new Error(`missing tool ${name}`);
  return found;
}
/*__jait_scope_open__*/{

try {
await (async()=>{

    const cancelRun = vi.fn(() => ({ id: "run-1" }));
    await toolNamed({ cancelRun }, "plan.run.cancel").execute({ runId: "run-1" }, context);
    __jait_capture(0, (cancelRun.mock.calls));
    await toolNamed({ cancelRun }, "plan.run.cancel").execute({ runId: "run-1", reason: "scope changed" }, context);
    __jait_capture(1, (cancelRun.mock.calls));
  
})();

} finally {

}
}

break;
}
default: throw new Error('unknown tailstatic fixture');
 }
 return __jait_observations;
}
