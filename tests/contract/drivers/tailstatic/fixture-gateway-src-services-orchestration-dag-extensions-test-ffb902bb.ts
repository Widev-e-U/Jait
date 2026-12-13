// Translated fixture from packages/gateway/src/services/orchestration/dag-extensions.test.ts; expected literals are in tail_static.rs.
import { type PlanGraphIssueCode, validatePlanGraph } from "../../../../packages/gateway/src/services/orchestration/dag.js";
import { TEST_PROTECT_GLOBS } from "../../../../packages/gateway/src/services/orchestration/resources.js";
import { createRequire as __jait_createRequire } from 'node:module';
import { observe as __jait_observe } from '../tailtransport.ts';
import { mkdir as __jait_mkdir } from 'node:fs/promises';
import { fileURLToPath as __jait_fileURLToPath } from 'node:url';
const __jait_original_url=new URL("../../../../packages/gateway/src/services/orchestration/dag-extensions.test.ts",import.meta.url).href;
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
case "tailstatic_packages_gateway_src_services_orchestration_dag_extensions_test_ts_23_3": {


const gate = { id: "check", label: "output exists", check: { kind: "artifact", path: "out/result.txt" } };
function task(id: string, extra: Record<string, unknown> = {}): Record<string, unknown> {
  return { id, title: `Task ${id}`, verification: [gate], ...extra };
}
function codesOf(tasks: unknown): PlanGraphIssueCode[] {
  const result = validatePlanGraph(tasks);
  return result.ok ? [] : result.issues.map((issue) => issue.code);
}
function only(extra: Record<string, unknown>) {
  const result = validatePlanGraph([task("A", extra)]);
  if (!result.ok) throw new Error(result.issues.map((issue) => issue.message).join("; "));
  return result.tasks[0]!;
}
/*__jait_scope_open__*/{

try {
await (async()=>{

    __jait_capture(0, (only({ resources: { reads: ["src"] } }).tools));
    __jait_capture(1, (only({ resources: { reads: ["src"], writes: ["docs"] } }).tools));
    __jait_capture(2, (only({ resources: {} }).tools));
    __jait_capture(3, (only({ worker: { kind: "acp", providerId: "codex" }, resources: { writes: ["src"] } }).tools));
  
})();

} finally {

}
}

break;
}
case "tailstatic_packages_gateway_src_services_orchestration_dag_extensions_test_ts_30_3": {


const gate = { id: "check", label: "output exists", check: { kind: "artifact", path: "out/result.txt" } };
function task(id: string, extra: Record<string, unknown> = {}): Record<string, unknown> {
  return { id, title: `Task ${id}`, verification: [gate], ...extra };
}
function codesOf(tasks: unknown): PlanGraphIssueCode[] {
  const result = validatePlanGraph(tasks);
  return result.ok ? [] : result.issues.map((issue) => issue.code);
}
function only(extra: Record<string, unknown>) {
  const result = validatePlanGraph([task("A", extra)]);
  if (!result.ok) throw new Error(result.issues.map((issue) => issue.message).join("; "));
  return result.tasks[0]!;
}
/*__jait_scope_open__*/{

try {
await (async()=>{

    __jait_capture(0, (only({ resources: {}, tools: ["web.search", "web.fetch"] }).tools));
  
})();

} finally {

}
}

break;
}
case "tailstatic_packages_gateway_src_services_orchestration_dag_extensions_test_ts_34_3": {


const gate = { id: "check", label: "output exists", check: { kind: "artifact", path: "out/result.txt" } };
function task(id: string, extra: Record<string, unknown> = {}): Record<string, unknown> {
  return { id, title: `Task ${id}`, verification: [gate], ...extra };
}
function codesOf(tasks: unknown): PlanGraphIssueCode[] {
  const result = validatePlanGraph(tasks);
  return result.ok ? [] : result.issues.map((issue) => issue.code);
}
function only(extra: Record<string, unknown>) {
  const result = validatePlanGraph([task("A", extra)]);
  if (!result.ok) throw new Error(result.issues.map((issue) => issue.message).join("; "));
  return result.tasks[0]!;
}
/*__jait_scope_open__*/{

try {
await (async()=>{

    __jait_capture(0, (codesOf([task("A", { resources: {}, tools: ["search"] })])));
    __jait_capture(1, (codesOf([task("A", { resources: { reads: ["src"] }, tools: ["file.write"] })])));
    // Commands need a writing task, so they only run in the task's own worktree.
    __jait_capture(2, (codesOf([task("A", { resources: { reads: ["."] }, tools: ["terminal.run"] })])));
    __jait_capture(3, (only({ resources: { writes: ["src"] }, tools: ["terminal.run", "search"] }).tools));
  
})();

} finally {

}
}

break;
}
case "tailstatic_packages_gateway_src_services_orchestration_dag_extensions_test_ts_42_3": {


const gate = { id: "check", label: "output exists", check: { kind: "artifact", path: "out/result.txt" } };
function task(id: string, extra: Record<string, unknown> = {}): Record<string, unknown> {
  return { id, title: `Task ${id}`, verification: [gate], ...extra };
}
function codesOf(tasks: unknown): PlanGraphIssueCode[] {
  const result = validatePlanGraph(tasks);
  return result.ok ? [] : result.issues.map((issue) => issue.code);
}
function only(extra: Record<string, unknown>) {
  const result = validatePlanGraph([task("A", extra)]);
  if (!result.ok) throw new Error(result.issues.map((issue) => issue.message).join("; "));
  return result.tasks[0]!;
}
/*__jait_scope_open__*/{

try {
await (async()=>{

    __jait_capture(0, (codesOf([task("A", { resources: {}, tools: ["browser.navigate"] })])));
    __jait_capture(1, (codesOf([task("A", { resources: {}, tools: "web.search" })])));
    __jait_capture(2, (codesOf([task("A", { worker: { kind: "acp", providerId: "codex" }, resources: { writes: ["src"] }, tools: ["file.read"] })])));
    __jait_capture(3, (codesOf([task("A", { worker: { kind: "none" }, resources: { reads: ["."] }, tools: ["file.read"] })])));
  
})();

} finally {

}
}

break;
}
case "tailstatic_packages_gateway_src_services_orchestration_dag_extensions_test_ts_52_3": {


const gate = { id: "check", label: "output exists", check: { kind: "artifact", path: "out/result.txt" } };
function task(id: string, extra: Record<string, unknown> = {}): Record<string, unknown> {
  return { id, title: `Task ${id}`, verification: [gate], ...extra };
}
function codesOf(tasks: unknown): PlanGraphIssueCode[] {
  const result = validatePlanGraph(tasks);
  return result.ok ? [] : result.issues.map((issue) => issue.code);
}
function only(extra: Record<string, unknown>) {
  const result = validatePlanGraph([task("A", extra)]);
  if (!result.ok) throw new Error(result.issues.map((issue) => issue.message).join("; "));
  return result.tasks[0]!;
}
/*__jait_scope_open__*/{

try {
await (async()=>{

    __jait_capture(0, (only({ worker: { kind: "agent", agentId: "019f-agent" }, resources: {} }).worker));
    __jait_capture(1, (only({ worker: { kind: "none" }, resources: { reads: ["."] } }).worker));
    __jait_capture(2, (only({ worker: { kind: "acp", providerId: "claude-code", model: "opus" }, resources: { writes: ["src"] } }).worker));
  
})();

} finally {

}
}

break;
}
case "tailstatic_packages_gateway_src_services_orchestration_dag_extensions_test_ts_59_3": {


const gate = { id: "check", label: "output exists", check: { kind: "artifact", path: "out/result.txt" } };
function task(id: string, extra: Record<string, unknown> = {}): Record<string, unknown> {
  return { id, title: `Task ${id}`, verification: [gate], ...extra };
}
function codesOf(tasks: unknown): PlanGraphIssueCode[] {
  const result = validatePlanGraph(tasks);
  return result.ok ? [] : result.issues.map((issue) => issue.code);
}
function only(extra: Record<string, unknown>) {
  const result = validatePlanGraph([task("A", extra)]);
  if (!result.ok) throw new Error(result.issues.map((issue) => issue.message).join("; "));
  return result.tasks[0]!;
}
/*__jait_scope_open__*/{

try {
await (async()=>{

    __jait_capture(0, (codesOf([task("A", { worker: { kind: "none" }, resources: { writes: ["src"] } })])));
    __jait_capture(1, (codesOf([task("A", { worker: { kind: "agent", agentId: "" } })])));
    __jait_capture(2, (codesOf([task("A", { worker: { kind: "robot" } })])));
  
})();

} finally {

}
}

break;
}
case "tailstatic_packages_gateway_src_services_orchestration_dag_extensions_test_ts_67_3": {


const gate = { id: "check", label: "output exists", check: { kind: "artifact", path: "out/result.txt" } };
function task(id: string, extra: Record<string, unknown> = {}): Record<string, unknown> {
  return { id, title: `Task ${id}`, verification: [gate], ...extra };
}
function codesOf(tasks: unknown): PlanGraphIssueCode[] {
  const result = validatePlanGraph(tasks);
  return result.ok ? [] : result.issues.map((issue) => issue.code);
}
function only(extra: Record<string, unknown>) {
  const result = validatePlanGraph([task("A", extra)]);
  if (!result.ok) throw new Error(result.issues.map((issue) => issue.message).join("; "));
  return result.tasks[0]!;
}
/*__jait_scope_open__*/{

try {
await (async()=>{

    const claims = only({ resources: { writes: ["src"], protects: ["src/fixtures.json"], protectTests: true } }).claims;
    __jait_capture(0, (claims.protects), (["src/fixtures.json", ...TEST_PROTECT_GLOBS]));
  
})();

} finally {

}
}

break;
}
case "tailstatic_packages_gateway_src_services_orchestration_dag_extensions_test_ts_72_3": {


const gate = { id: "check", label: "output exists", check: { kind: "artifact", path: "out/result.txt" } };
function task(id: string, extra: Record<string, unknown> = {}): Record<string, unknown> {
  return { id, title: `Task ${id}`, verification: [gate], ...extra };
}
function codesOf(tasks: unknown): PlanGraphIssueCode[] {
  const result = validatePlanGraph(tasks);
  return result.ok ? [] : result.issues.map((issue) => issue.code);
}
function only(extra: Record<string, unknown>) {
  const result = validatePlanGraph([task("A", extra)]);
  if (!result.ok) throw new Error(result.issues.map((issue) => issue.message).join("; "));
  return result.tasks[0]!;
}
/*__jait_scope_open__*/{

try {
await (async()=>{

    __jait_capture(0, (codesOf([task("A", { resources: { reads: ["src"], protectTests: true } })])));
    __jait_capture(1, (codesOf([task("A", { resources: { writes: ["src"], protectTests: "yes" } })])));
  
})();

} finally {

}
}

break;
}
case "tailstatic_packages_gateway_src_services_orchestration_dag_extensions_test_ts_81_3": {


const gate = { id: "check", label: "output exists", check: { kind: "artifact", path: "out/result.txt" } };
function task(id: string, extra: Record<string, unknown> = {}): Record<string, unknown> {
  return { id, title: `Task ${id}`, verification: [gate], ...extra };
}
function codesOf(tasks: unknown): PlanGraphIssueCode[] {
  const result = validatePlanGraph(tasks);
  return result.ok ? [] : result.issues.map((issue) => issue.code);
}
function only(extra: Record<string, unknown>) {
  const result = validatePlanGraph([task("A", extra)]);
  if (!result.ok) throw new Error(result.issues.map((issue) => issue.message).join("; "));
  return result.tasks[0]!;
}
/*__jait_scope_open__*/{
const withGate = (check: unknown) => [task("A", { resources: {}, verification: [{ id: "g", label: "gate", check }] })];

try {
await (async()=>{

    __jait_capture(0, (codesOf(withGate({ kind: "content", path: "docs/r.md", contains: ["## Sources"], matches: "https?://", minBytes: 10 }))));
    __jait_capture(1, (codesOf(withGate({ kind: "json", path: "out/a.json" }))));
    __jait_capture(2, (codesOf(withGate({
      kind: "json", path: "out/a.json",
      schema: { type: "object", required: ["items"], properties: { items: { type: "array", minItems: 1, items: { type: "string" } } } },
    }))));
    __jait_capture(3, (codesOf(withGate({ kind: "review", criteria: "Answers the question", paths: ["docs/r.md"], model: "gemma4:e4b", backend: "ollama" }))));
  
})();

} finally {

}
}

break;
}
case "tailstatic_packages_gateway_src_services_orchestration_dag_extensions_test_ts_91_3": {


const gate = { id: "check", label: "output exists", check: { kind: "artifact", path: "out/result.txt" } };
function task(id: string, extra: Record<string, unknown> = {}): Record<string, unknown> {
  return { id, title: `Task ${id}`, verification: [gate], ...extra };
}
function codesOf(tasks: unknown): PlanGraphIssueCode[] {
  const result = validatePlanGraph(tasks);
  return result.ok ? [] : result.issues.map((issue) => issue.code);
}
function only(extra: Record<string, unknown>) {
  const result = validatePlanGraph([task("A", extra)]);
  if (!result.ok) throw new Error(result.issues.map((issue) => issue.message).join("; "));
  return result.tasks[0]!;
}
/*__jait_scope_open__*/{
const withGate = (check: unknown) => [task("A", { resources: {}, verification: [{ id: "g", label: "gate", check }] })];

try {
await (async()=>{

    __jait_capture(0, (codesOf(withGate({ kind: "content", path: "../x", contains: ["a"] }))));
    __jait_capture(1, (codesOf(withGate({ kind: "content", path: "docs/r.md" }))));
    __jait_capture(2, (codesOf(withGate({ kind: "content", path: "docs/r.md", matches: "(" }))));
    __jait_capture(3, (codesOf(withGate({ kind: "json", path: "out/*.json" }))));
    __jait_capture(4, (codesOf(withGate({ kind: "json", path: "out/a.json", schema: { $ref: "#/x" } }))));
    __jait_capture(5, (codesOf(withGate({ kind: "review", criteria: "" }))));
    __jait_capture(6, (codesOf(withGate({ kind: "review", criteria: "ok", backend: "ollama" }))));
    __jait_capture(7, (codesOf(withGate({ kind: "script", path: "x" }))));
  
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
