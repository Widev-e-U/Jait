// Translated fixture from packages/gateway/src/services/orchestration/in-process-worker.test.ts; expected literals are in tail_static.rs.
import { loadConfig } from "../../../../packages/gateway/src/config.js";
import { ToolRegistry } from "../../../../packages/gateway/src/tools/registry.js";
import type { UserService } from "../../../../packages/gateway/src/services/users.js";
import type { SubAgentRunRequest } from "../../../../packages/gateway/src/services/orchestration/executor.js";
import { createInProcessWorkflowWorker } from "../../../../packages/gateway/src/services/orchestration/in-process-worker.js";
import { vi } from '../tailmock.ts';
import { createRequire as __jait_createRequire } from 'node:module';
import { observe as __jait_observe } from '../tailtransport.ts';
import { mkdir as __jait_mkdir } from 'node:fs/promises';
import { fileURLToPath as __jait_fileURLToPath } from 'node:url';
const __jait_original_url=new URL("../../../../packages/gateway/src/services/orchestration/in-process-worker.test.ts",import.meta.url).href;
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
case "tailstatic_packages_gateway_src_services_orchestration_in_process_worker_test_ts_31_3": {


const request: SubAgentRunRequest = {
  userId: "workflow-owner", runId: "run", taskId: "task", attemptId: "attempt",
  prompt: "Summarize the supplied dependency result.", timeoutMs: 1000,
  claims: { reads: [], writes: [] }, worker: { kind: "jait" }, workspace: null, signal: new AbortController().signal,
};
function setup(overrides: Partial<ReturnType<UserService["getSettings"]>> = {}) {
  const execute = vi.fn();
  const registry = new ToolRegistry();
  registry.register({ name: "fixture.write", description: "Write a fixture", parameters: { type: "object", properties: {} }, execute });
  const settings = {
    chatProvider: "jait", jaitBackend: "openai", selectedModel: "fixture-model",
    apiKeys: { OPENAI_API_KEY: "owner-key", OPENAI_BASE_URL: "https://fixture.example.test/v1" },
    ...overrides,
  } as ReturnType<UserService["getSettings"]>;
  const getSettings = vi.fn().mockReturnValue(settings);
  const worker = createInProcessWorkflowWorker(loadConfig(), { getSettings }, registry);
  return { worker, getSettings, execute };
}
const __jait_hook_1396 = () => vi.unstubAllGlobals();
/*__jait_scope_open__*/{

try {
await (async()=>{

    const report = '{"taskId":"task","attemptId":"attempt"}';
    const fetch = vi.fn().mockResolvedValue(new Response([
      `data: ${JSON.stringify({ choices: [{ delta: { content: `[INFORM] ${report}` } }] })}\n\n`,
      'data: {"choices":[{"delta":{},"finish_reason":"stop"}]}\n\n',
      "data: [DONE]\n\n",
    ].join(""), { headers: { "Content-Type": "text/event-stream" } }));
    vi.stubGlobal("fetch", fetch);
    const { worker, getSettings, execute } = setup();
    const recordAgentRef = vi.fn();
    await __jait_captureResolved(0, (worker.run({ ...request, recordAgentRef })), ({ text: report }));
    __jait_capture(1, (recordAgentRef.mock.calls));
    __jait_capture(2, (recordAgentRef.mock.invocationCallOrder[0]), (fetch.mock.invocationCallOrder[0]!));
    __jait_capture(3, (getSettings.mock.calls), ([request.userId]));
    const [url, init] = fetch.mock.calls[0]!;
    __jait_capture(4, (String(url)));
    __jait_capture(5, (new Headers(init.headers).get("authorization")));
    const body = JSON.parse(init.body);
    __jait_capture(6, (body.model));
    __jait_capture(7, (body.messages), ({ role: "user", content: request.prompt }));
    __jait_captureType(8, (body.tools));
    __jait_capture(9, (execute.mock.calls));
  
})();

} finally {
await __jait_hook_1396();
}
}

break;
}
case "tailstatic_packages_gateway_src_services_orchestration_in_process_worker_test_ts_55_3": {


const request: SubAgentRunRequest = {
  userId: "workflow-owner", runId: "run", taskId: "task", attemptId: "attempt",
  prompt: "Summarize the supplied dependency result.", timeoutMs: 1000,
  claims: { reads: [], writes: [] }, worker: { kind: "jait" }, workspace: null, signal: new AbortController().signal,
};
function setup(overrides: Partial<ReturnType<UserService["getSettings"]>> = {}) {
  const execute = vi.fn();
  const registry = new ToolRegistry();
  registry.register({ name: "fixture.write", description: "Write a fixture", parameters: { type: "object", properties: {} }, execute });
  const settings = {
    chatProvider: "jait", jaitBackend: "openai", selectedModel: "fixture-model",
    apiKeys: { OPENAI_API_KEY: "owner-key", OPENAI_BASE_URL: "https://fixture.example.test/v1" },
    ...overrides,
  } as ReturnType<UserService["getSettings"]>;
  const getSettings = vi.fn().mockReturnValue(settings);
  const worker = createInProcessWorkflowWorker(loadConfig(), { getSettings }, registry);
  return { worker, getSettings, execute };
}
const __jait_hook_1396 = () => vi.unstubAllGlobals();
/*__jait_scope_open__*/{

try {
await (async()=>{

    const report = '{"taskId":"task","attemptId":"attempt"}';
    // Ollama's native /api/chat streams NDJSON.
    const fetch = vi.fn().mockResolvedValue(new Response([
      JSON.stringify({ message: { role: "assistant", content: `[INFORM] ${report}` }, done: false }),
      JSON.stringify({ message: { role: "assistant", content: "" }, done: true, done_reason: "stop" }),
      "",
    ].join("\n"), { headers: { "Content-Type": "application/x-ndjson" } }));
    vi.stubGlobal("fetch", fetch);
    const { worker } = setup({
      chatProvider: "claude-code", selectedModel: "opus",
      apiKeys: { OLLAMA_URL: "http://ollama.fixture.test:11434" },
    });
    const planned = { ...request, worker: { kind: "jait" as const, backend: "ollama" as const, model: "deepseek-v4.1-flash:cloud" } };
    await __jait_captureResolved(0, (worker.run(planned)), ({ text: report }));
    const [url, init] = fetch.mock.calls[0]!;
    __jait_capture(1, (String(url)));
    __jait_capture(2, (JSON.parse(init.body).model));
  
})();

} finally {
await __jait_hook_1396();
}
}

break;
}
case "tailstatic_packages_gateway_src_services_orchestration_in_process_worker_test_ts_75_3": {


const request: SubAgentRunRequest = {
  userId: "workflow-owner", runId: "run", taskId: "task", attemptId: "attempt",
  prompt: "Summarize the supplied dependency result.", timeoutMs: 1000,
  claims: { reads: [], writes: [] }, worker: { kind: "jait" }, workspace: null, signal: new AbortController().signal,
};
function setup(overrides: Partial<ReturnType<UserService["getSettings"]>> = {}) {
  const execute = vi.fn();
  const registry = new ToolRegistry();
  registry.register({ name: "fixture.write", description: "Write a fixture", parameters: { type: "object", properties: {} }, execute });
  const settings = {
    chatProvider: "jait", jaitBackend: "openai", selectedModel: "fixture-model",
    apiKeys: { OPENAI_API_KEY: "owner-key", OPENAI_BASE_URL: "https://fixture.example.test/v1" },
    ...overrides,
  } as ReturnType<UserService["getSettings"]>;
  const getSettings = vi.fn().mockReturnValue(settings);
  const worker = createInProcessWorkflowWorker(loadConfig(), { getSettings }, registry);
  return { worker, getSettings, execute };
}
const __jait_hook_1396 = () => vi.unstubAllGlobals();
/*__jait_scope_open__*/{

try {
await (async()=>{

    vi.stubGlobal("fetch", vi.fn().mockResolvedValue(new Response(
      JSON.stringify({ error: { message: "Incorrect API key provided", code: "invalid_api_key" } }),
      { status: 401, headers: { "Content-Type": "application/json" } },
    )));
    const { worker } = setup();
    await __jait_rejected(0, worker.run(request));
  
})();

} finally {
await __jait_hook_1396();
}
}

break;
}
case "tailstatic_packages_gateway_src_services_orchestration_in_process_worker_test_ts_84_3": {


const request: SubAgentRunRequest = {
  userId: "workflow-owner", runId: "run", taskId: "task", attemptId: "attempt",
  prompt: "Summarize the supplied dependency result.", timeoutMs: 1000,
  claims: { reads: [], writes: [] }, worker: { kind: "jait" }, workspace: null, signal: new AbortController().signal,
};
function setup(overrides: Partial<ReturnType<UserService["getSettings"]>> = {}) {
  const execute = vi.fn();
  const registry = new ToolRegistry();
  registry.register({ name: "fixture.write", description: "Write a fixture", parameters: { type: "object", properties: {} }, execute });
  const settings = {
    chatProvider: "jait", jaitBackend: "openai", selectedModel: "fixture-model",
    apiKeys: { OPENAI_API_KEY: "owner-key", OPENAI_BASE_URL: "https://fixture.example.test/v1" },
    ...overrides,
  } as ReturnType<UserService["getSettings"]>;
  const getSettings = vi.fn().mockReturnValue(settings);
  const worker = createInProcessWorkflowWorker(loadConfig(), { getSettings }, registry);
  return { worker, getSettings, execute };
}
const __jait_hook_1396 = () => vi.unstubAllGlobals();
/*__jait_scope_open__*/{

try {
await (async()=>{

    const fetch = vi.fn();
    vi.stubGlobal("fetch", fetch);
    const { worker } = setup();
    const acp = setup({ chatProvider: "codex" });
    await __jait_rejected(0, worker.run({ ...request, claims: { reads: [], writes: ["."] } }));
    await __jait_rejected(1, acp.worker.run(request));
    await __jait_rejected(2, setup({ selectedModel: null }).worker.run(request));
    __jait_capture(3, (fetch.mock.calls));
  
})();

} finally {
await __jait_hook_1396();
}
}

break;
}
case "tailstatic_packages_gateway_src_services_orchestration_in_process_worker_test_ts_95_3": {


const request: SubAgentRunRequest = {
  userId: "workflow-owner", runId: "run", taskId: "task", attemptId: "attempt",
  prompt: "Summarize the supplied dependency result.", timeoutMs: 1000,
  claims: { reads: [], writes: [] }, worker: { kind: "jait" }, workspace: null, signal: new AbortController().signal,
};
function setup(overrides: Partial<ReturnType<UserService["getSettings"]>> = {}) {
  const execute = vi.fn();
  const registry = new ToolRegistry();
  registry.register({ name: "fixture.write", description: "Write a fixture", parameters: { type: "object", properties: {} }, execute });
  const settings = {
    chatProvider: "jait", jaitBackend: "openai", selectedModel: "fixture-model",
    apiKeys: { OPENAI_API_KEY: "owner-key", OPENAI_BASE_URL: "https://fixture.example.test/v1" },
    ...overrides,
  } as ReturnType<UserService["getSettings"]>;
  const getSettings = vi.fn().mockReturnValue(settings);
  const worker = createInProcessWorkflowWorker(loadConfig(), { getSettings }, registry);
  return { worker, getSettings, execute };
}
const __jait_hook_1396 = () => vi.unstubAllGlobals();
/*__jait_scope_open__*/{

try {
await (async()=>{

    const controller = new AbortController();
    let onRequest!: (signal: AbortSignal) => void;
    const requested = new Promise<AbortSignal>((resolve) => { onRequest = resolve; });
    vi.stubGlobal("fetch", vi.fn((_url: string, init: RequestInit) => new Promise((_resolve, reject) => {
      const signal = init.signal!;
      signal.addEventListener("abort", () => reject(signal.reason), { once: true });
      onRequest(signal);
    })));
    const { worker } = setup();
    const result = worker.run({ ...request, signal: controller.signal });
    const modelSignal = await requested;
    const cancelled = __jait_captureRejected(0, (result));
    controller.abort();
    await cancelled;
    __jait_capture(1, (modelSignal.aborted));
  
})();

} finally {
await __jait_hook_1396();
}
}

break;
}
default: throw new Error('unknown tailstatic fixture');
 }
 return __jait_observations;
}
