// Translated fixture from packages/gateway/src/tools/agent-tools-consent.test.ts; expected literals are in tail_static.rs.
import { createAgentSpawnTool } from "../../../../packages/gateway/src/tools/agent-tools.js";
import type { ToolContext, ToolResult } from "../../../../packages/gateway/src/tools/contracts.js";
import type { ToolRegistry } from "../../../../packages/gateway/src/tools/registry.js";
import { vi } from '../tailmock.ts';
import { createRequire as __jait_createRequire } from 'node:module';
import { observe as __jait_observe } from '../tailtransport.ts';
import { mkdir as __jait_mkdir } from 'node:fs/promises';
import { fileURLToPath as __jait_fileURLToPath } from 'node:url';
const __jait_original_url=new URL("../../../../packages/gateway/src/tools/agent-tools-consent.test.ts",import.meta.url).href;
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
case "tailstatic_packages_gateway_src_tools_agent_tools_consent_test_ts_51_3": {


const baseContext: ToolContext = {
  sessionId: "chat-1",
  actionId: "action-1",
  projectRoot: "/repo",
  requestedBy: "chat",
  userId: "user-1",
  providerId: "jait",
};
function stream(chunks: string[]): Response {
  return new Response(new ReadableStream<Uint8Array>({
    start(controller) {
      const encoder = new TextEncoder();
      for (const chunk of chunks) controller.enqueue(encoder.encode(chunk));
      controller.close();
    },
  }), { status: 200 });
}
function stubModelWithOneToolCall(): void {
  let round = 0;
  vi.spyOn(globalThis, "fetch").mockImplementation(async () => stream(round++ === 0
    ? [
      'data: {"choices":[{"delta":{"tool_calls":[{"index":0,"id":"call-1","type":"function","function":{"name":"file_read","arguments":"{\\"path\\":\\"a.txt\\"}"}}]}}]}\n\n',
      'data: {"choices":[{"delta":{},"finish_reason":"tool_calls"}]}\n\n',
      "data: [DONE]\n\n",
    ]
    : [
      'data: {"choices":[{"delta":{"content":"[INFORM] read it"}}]}\n\n',
      'data: {"choices":[{"delta":{},"finish_reason":"stop"}]}\n\n',
      "data: [DONE]\n\n",
    ]));
}
const fileReadDef = { name: "file.read", description: "Read a file", parameters: { type: "object", properties: { path: { type: "string" } } } };
function registry(execute: (...args: unknown[]) => Promise<ToolResult>): ToolRegistry {
  return { has: () => true, get: () => fileReadDef, list: () => [fileReadDef], execute } as unknown as ToolRegistry;
}
const llm = () => ({ openaiApiKey: "k", openaiBaseUrl: "https://llm.test", openaiModel: "m", contextWindow: 100_000 });
/*__jait_scope_open__*/{
const __jait_hook_1865 = () => vi.restoreAllMocks();

try {
await (async()=>{

    stubModelWithOneToolCall();
    const direct = vi.fn(async () => ({ ok: true, message: "direct" }));
    const consent = vi.fn(async (_name: string, _input: unknown, _context: ToolContext) => ({ ok: true, message: "file contents" }));
    const tool = createAgentSpawnTool({ toolRegistry: registry(direct), getLLMConfig: llm, consentExecuteTool: consent });
    const result = await tool.execute({ prompt: "read a.txt", description: "Reader", allowedTools: "file.read" }, baseContext);
    __jait_capture(0, (result.ok));
    __jait_capture(1, (direct.mock.calls));
    __jait_capture(2, (consent.mock.calls));
    const [name, input, context] = consent.mock.calls[0]!;
    __jait_capture(3, (name));
    __jait_capture(4, (input));
    // The sub-agent keeps its own session for execution and asks in the parent chat.
    __jait_capture(5, (context.sessionId));
    __jait_capture(6, (context.consentSessionId));
    __jait_capture(7, (context.requestedBy));
  
})();

} finally {
await __jait_hook_1865();
}
}

break;
}
case "tailstatic_packages_gateway_src_tools_agent_tools_consent_test_ts_69_3": {


const baseContext: ToolContext = {
  sessionId: "chat-1",
  actionId: "action-1",
  projectRoot: "/repo",
  requestedBy: "chat",
  userId: "user-1",
  providerId: "jait",
};
function stream(chunks: string[]): Response {
  return new Response(new ReadableStream<Uint8Array>({
    start(controller) {
      const encoder = new TextEncoder();
      for (const chunk of chunks) controller.enqueue(encoder.encode(chunk));
      controller.close();
    },
  }), { status: 200 });
}
function stubModelWithOneToolCall(): void {
  let round = 0;
  vi.spyOn(globalThis, "fetch").mockImplementation(async () => stream(round++ === 0
    ? [
      'data: {"choices":[{"delta":{"tool_calls":[{"index":0,"id":"call-1","type":"function","function":{"name":"file_read","arguments":"{\\"path\\":\\"a.txt\\"}"}}]}}]}\n\n',
      'data: {"choices":[{"delta":{},"finish_reason":"tool_calls"}]}\n\n',
      "data: [DONE]\n\n",
    ]
    : [
      'data: {"choices":[{"delta":{"content":"[INFORM] read it"}}]}\n\n',
      'data: {"choices":[{"delta":{},"finish_reason":"stop"}]}\n\n',
      "data: [DONE]\n\n",
    ]));
}
const fileReadDef = { name: "file.read", description: "Read a file", parameters: { type: "object", properties: { path: { type: "string" } } } };
function registry(execute: (...args: unknown[]) => Promise<ToolResult>): ToolRegistry {
  return { has: () => true, get: () => fileReadDef, list: () => [fileReadDef], execute } as unknown as ToolRegistry;
}
const llm = () => ({ openaiApiKey: "k", openaiBaseUrl: "https://llm.test", openaiModel: "m", contextWindow: 100_000 });
/*__jait_scope_open__*/{
const __jait_hook_1865 = () => vi.restoreAllMocks();

try {
await (async()=>{

    stubModelWithOneToolCall();
    const consent = vi.fn(async () => ({ ok: true, message: "ok" }));
    const tool = createAgentSpawnTool({ toolRegistry: registry(vi.fn()), getLLMConfig: llm, consentExecuteTool: consent });
    await tool.execute({ prompt: "read a.txt", description: "Reader", allowedTools: "file.read" }, { ...baseContext, requestedBy: "scheduler" });
    __jait_capture(0, ((consent.mock.calls[0] as unknown[] | undefined)?.[2]));
  
})();

} finally {
await __jait_hook_1865();
}
}

break;
}
case "tailstatic_packages_gateway_src_tools_agent_tools_consent_test_ts_77_3": {


const baseContext: ToolContext = {
  sessionId: "chat-1",
  actionId: "action-1",
  projectRoot: "/repo",
  requestedBy: "chat",
  userId: "user-1",
  providerId: "jait",
};
function stream(chunks: string[]): Response {
  return new Response(new ReadableStream<Uint8Array>({
    start(controller) {
      const encoder = new TextEncoder();
      for (const chunk of chunks) controller.enqueue(encoder.encode(chunk));
      controller.close();
    },
  }), { status: 200 });
}
function stubModelWithOneToolCall(): void {
  let round = 0;
  vi.spyOn(globalThis, "fetch").mockImplementation(async () => stream(round++ === 0
    ? [
      'data: {"choices":[{"delta":{"tool_calls":[{"index":0,"id":"call-1","type":"function","function":{"name":"file_read","arguments":"{\\"path\\":\\"a.txt\\"}"}}]}}]}\n\n',
      'data: {"choices":[{"delta":{},"finish_reason":"tool_calls"}]}\n\n',
      "data: [DONE]\n\n",
    ]
    : [
      'data: {"choices":[{"delta":{"content":"[INFORM] read it"}}]}\n\n',
      'data: {"choices":[{"delta":{},"finish_reason":"stop"}]}\n\n',
      "data: [DONE]\n\n",
    ]));
}
const fileReadDef = { name: "file.read", description: "Read a file", parameters: { type: "object", properties: { path: { type: "string" } } } };
function registry(execute: (...args: unknown[]) => Promise<ToolResult>): ToolRegistry {
  return { has: () => true, get: () => fileReadDef, list: () => [fileReadDef], execute } as unknown as ToolRegistry;
}
const llm = () => ({ openaiApiKey: "k", openaiBaseUrl: "https://llm.test", openaiModel: "m", contextWindow: 100_000 });
/*__jait_scope_open__*/{
const __jait_hook_1865 = () => vi.restoreAllMocks();

try {
await (async()=>{

    stubModelWithOneToolCall();
    const direct = vi.fn(async () => ({ ok: true, message: "direct" }));
    const tool = createAgentSpawnTool({ toolRegistry: registry(direct), getLLMConfig: llm });
    await tool.execute({ prompt: "read a.txt", description: "Reader", allowedTools: "file.read" }, baseContext);
    __jait_capture(0, (direct.mock.calls));
  
})();

} finally {
await __jait_hook_1865();
}
}

break;
}
default: throw new Error('unknown tailstatic fixture');
 }
 return __jait_observations;
}
