// Translated fixture from packages/gateway/src/tools/agent-loop-compaction.test.ts; expected literals are in tail_static.rs.
import { computeContextUsage } from "../../../../packages/gateway/src/tools/token-estimator.js";
import { __testUtils, compactActiveTurnHistory, generateLLMConversationSummary, pruneHistory, type AgentMessage, type LLMConfig } from "../../../../packages/gateway/src/tools/agent-loop.js";
import { vi } from '../tailmock.ts';
import { createRequire as __jait_createRequire } from 'node:module';
import { observe as __jait_observe } from '../tailtransport.ts';
import { mkdir as __jait_mkdir } from 'node:fs/promises';
import { fileURLToPath as __jait_fileURLToPath } from 'node:url';
const __jait_original_url=new URL("../../../../packages/gateway/src/tools/agent-loop-compaction.test.ts",import.meta.url).href;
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
case "tailstatic_packages_gateway_src_tools_agent_loop_compaction_test_ts_29_3": {


const llm: LLMConfig = { backend: "ollama", openaiBaseUrl: "http://fixture.invalid/v1", openaiApiKey: "fixture", openaiModel: "fixture", contextWindow: 8000 };
function model() {
  const requests: any[] = [];
  vi.stubGlobal("fetch", vi.fn(async (_url: unknown, init?: RequestInit) => {
    const body = JSON.parse(String(init?.body));
    requests.push(body);
    const input = JSON.stringify(body.messages);
    return Response.json({ message: { content: input.includes("scope-expires-at-18:00") ? "Keep scope-expires-at-18:00; tests passed; next verify rollback." : "tests passed; next verify rollback." } });
  }));
  return requests;
}
const __jait_hook_437 = () => vi.unstubAllGlobals();
/*__jait_scope_open__*/{
function imageRequest(): AgentMessage {
    // Match the content-part array created by routes/chat.ts for attachments.
    return { role: "user", content: [
      { type: "text", text: "Remove the orange dot and center the Agents button" },
      { type: "image_url", image_url: { url: "data:image/png;base64,PRIVATE_IMAGE_BYTES" } },
      { type: "text", text: "[File: apps/web/src/button.tsx] preserve the label" },
    ] as unknown as string };
  }

try {
await (async()=>{

    const summary = __testUtils.buildStructuredConversationSummary([imageRequest()]);
    __jait_capture(0, (summary));
    __jait_capture(1, (summary));
    __jait_capture(2, (summary));
    __jait_capture(3, (summary));
    __jait_capture(4, (summary));
  
})();

} finally {
await __jait_hook_437();
}
}

break;
}
case "tailstatic_packages_gateway_src_tools_agent_loop_compaction_test_ts_38_3": {


const llm: LLMConfig = { backend: "ollama", openaiBaseUrl: "http://fixture.invalid/v1", openaiApiKey: "fixture", openaiModel: "fixture", contextWindow: 8000 };
function model() {
  const requests: any[] = [];
  vi.stubGlobal("fetch", vi.fn(async (_url: unknown, init?: RequestInit) => {
    const body = JSON.parse(String(init?.body));
    requests.push(body);
    const input = JSON.stringify(body.messages);
    return Response.json({ message: { content: input.includes("scope-expires-at-18:00") ? "Keep scope-expires-at-18:00; tests passed; next verify rollback." : "tests passed; next verify rollback." } });
  }));
  return requests;
}
const __jait_hook_437 = () => vi.unstubAllGlobals();
/*__jait_scope_open__*/{
function imageRequest(): AgentMessage {
    // Match the content-part array created by routes/chat.ts for attachments.
    return { role: "user", content: [
      { type: "text", text: "Remove the orange dot and center the Agents button" },
      { type: "image_url", image_url: { url: "data:image/png;base64,PRIVATE_IMAGE_BYTES" } },
      { type: "text", text: "[File: apps/web/src/button.tsx] preserve the label" },
    ] as unknown as string };
  }

try {
await (async()=>{

    const requests = model();
    await generateLLMConversationSummary([imageRequest()], llm);
    const input = JSON.stringify(requests[0].messages);
    __jait_capture(0, (input));
    __jait_capture(1, (input));
    __jait_capture(2, (input));
    __jait_capture(3, (input));
  
})();

} finally {
await __jait_hook_437();
}
}

break;
}
case "tailstatic_packages_gateway_src_tools_agent_loop_compaction_test_ts_48_3": {


const llm: LLMConfig = { backend: "ollama", openaiBaseUrl: "http://fixture.invalid/v1", openaiApiKey: "fixture", openaiModel: "fixture", contextWindow: 8000 };
function model() {
  const requests: any[] = [];
  vi.stubGlobal("fetch", vi.fn(async (_url: unknown, init?: RequestInit) => {
    const body = JSON.parse(String(init?.body));
    requests.push(body);
    const input = JSON.stringify(body.messages);
    return Response.json({ message: { content: input.includes("scope-expires-at-18:00") ? "Keep scope-expires-at-18:00; tests passed; next verify rollback." : "tests passed; next verify rollback." } });
  }));
  return requests;
}
const __jait_hook_437 = () => vi.unstubAllGlobals();
/*__jait_scope_open__*/{
function imageRequest(): AgentMessage {
    // Match the content-part array created by routes/chat.ts for attachments.
    return { role: "user", content: [
      { type: "text", text: "Remove the orange dot and center the Agents button" },
      { type: "image_url", image_url: { url: "data:image/png;base64,PRIVATE_IMAGE_BYTES" } },
      { type: "text", text: "[File: apps/web/src/button.tsx] preserve the label" },
    ] as unknown as string };
  }

try {
await (async()=>{

    vi.stubGlobal("fetch", vi.fn(async () => new Response("", { status: 503 })));
    const summary = await generateLLMConversationSummary([imageRequest()], llm);
    __jait_capture(0, (summary));
    __jait_capture(1, (summary));
    __jait_capture(2, (summary));
    __jait_capture(3, (summary));
  
})();

} finally {
await __jait_hook_437();
}
}

break;
}
case "tailstatic_packages_gateway_src_tools_agent_loop_compaction_test_ts_57_3": {


const llm: LLMConfig = { backend: "ollama", openaiBaseUrl: "http://fixture.invalid/v1", openaiApiKey: "fixture", openaiModel: "fixture", contextWindow: 8000 };
function model() {
  const requests: any[] = [];
  vi.stubGlobal("fetch", vi.fn(async (_url: unknown, init?: RequestInit) => {
    const body = JSON.parse(String(init?.body));
    requests.push(body);
    const input = JSON.stringify(body.messages);
    return Response.json({ message: { content: input.includes("scope-expires-at-18:00") ? "Keep scope-expires-at-18:00; tests passed; next verify rollback." : "tests passed; next verify rollback." } });
  }));
  return requests;
}
const __jait_hook_437 = () => vi.unstubAllGlobals();
/*__jait_scope_open__*/{
function imageRequest(): AgentMessage {
    // Match the content-part array created by routes/chat.ts for attachments.
    return { role: "user", content: [
      { type: "text", text: "Remove the orange dot and center the Agents button" },
      { type: "image_url", image_url: { url: "data:image/png;base64,PRIVATE_IMAGE_BYTES" } },
      { type: "text", text: "[File: apps/web/src/button.tsx] preserve the label" },
    ] as unknown as string };
  }

try {
await (async()=>{

    const request = imageRequest();
    const original = structuredClone(request);
    const history: AgentMessage[] = [
      { role: "system", content: "base" },
      request,
      { role: "assistant", content: "x".repeat(18000) },
      { role: "user", content: "continue" },
    ];
    __jait_capture(0, (await pruneHistory(history, 2000, [])));
    __jait_capture(1, (history.some(m => m.role === "user" && m.content.includes("Remove the orange dot"))));
    __jait_capture(2, (history.at(-1)?.content));
    __jait_capture(3, (request), (original));
  
})();

} finally {
await __jait_hook_437();
}
}

break;
}
case "tailstatic_packages_gateway_src_tools_agent_loop_compaction_test_ts_74_3": {


const llm: LLMConfig = { backend: "ollama", openaiBaseUrl: "http://fixture.invalid/v1", openaiApiKey: "fixture", openaiModel: "fixture", contextWindow: 8000 };
function model() {
  const requests: any[] = [];
  vi.stubGlobal("fetch", vi.fn(async (_url: unknown, init?: RequestInit) => {
    const body = JSON.parse(String(init?.body));
    requests.push(body);
    const input = JSON.stringify(body.messages);
    return Response.json({ message: { content: input.includes("scope-expires-at-18:00") ? "Keep scope-expires-at-18:00; tests passed; next verify rollback." : "tests passed; next verify rollback." } });
  }));
  return requests;
}
const __jait_hook_437 = () => vi.unstubAllGlobals();
/*__jait_scope_open__*/{

try {
await (async()=>{

    const requests = model();
    const history: AgentMessage[] = [
      { role: "system", content: "base instructions" },
      { role: "system", content: "[conversation-summary]scope-expires-at-18:00[/conversation-summary]" },
      { role: "user", content: "Prepare rollback " + "x".repeat(10000) },
      { role: "assistant", content: "Tests passed " + "x".repeat(10000) },
      { role: "user", content: "Verify changes" },
    ];
    for (let pass = 0; pass < 2; pass++) {
      __jait_capture(0, (await pruneHistory(history, 2000, [], { summaryGenerator: removed => generateLLMConversationSummary(removed, llm) })));
      __jait_capture(1, (history.filter(m => m.content.includes("[conversation-summary]")).length));
      __jait_capture(2, (history.find(m => m.content.includes("[conversation-summary]"))?.content));
      history.push({ role: "assistant", content: "More evidence " + "y".repeat(15000) }, { role: "user", content: "Continue verification" });
    }
    __jait_capture(3, (requests));
  
})();

} finally {
await __jait_hook_437();
}
}

break;
}
case "tailstatic_packages_gateway_src_tools_agent_loop_compaction_test_ts_92_3": {


const llm: LLMConfig = { backend: "ollama", openaiBaseUrl: "http://fixture.invalid/v1", openaiApiKey: "fixture", openaiModel: "fixture", contextWindow: 8000 };
function model() {
  const requests: any[] = [];
  vi.stubGlobal("fetch", vi.fn(async (_url: unknown, init?: RequestInit) => {
    const body = JSON.parse(String(init?.body));
    requests.push(body);
    const input = JSON.stringify(body.messages);
    return Response.json({ message: { content: input.includes("scope-expires-at-18:00") ? "Keep scope-expires-at-18:00; tests passed; next verify rollback." : "tests passed; next verify rollback." } });
  }));
  return requests;
}
const __jait_hook_437 = () => vi.unstubAllGlobals();
/*__jait_scope_open__*/{

try {
await (async()=>{

    const requests = model();
    await generateLLMConversationSummary([
      { role: "assistant", content: "Run verification", thinking: "unnecessary-internal-narrative" },
      { role: "tool", content: "header " + "x".repeat(4000) + " FINAL: 7 passed", tool_call_id: "c1" },
    ], llm);
    const input = JSON.stringify(requests[0].messages);
    __jait_capture(0, (input));
    __jait_capture(1, (input));
    const inputTokens = computeContextUsage(requests[0].messages, [], llm.contextWindow).total;
    __jait_capture(2, (inputTokens + requests[0].options.num_predict), (llm.contextWindow));
    __jait_capture(3, (input));
  
})();

} finally {
await __jait_hook_437();
}
}

break;
}
case "tailstatic_packages_gateway_src_tools_agent_loop_compaction_test_ts_106_3": {


const llm: LLMConfig = { backend: "ollama", openaiBaseUrl: "http://fixture.invalid/v1", openaiApiKey: "fixture", openaiModel: "fixture", contextWindow: 8000 };
function model() {
  const requests: any[] = [];
  vi.stubGlobal("fetch", vi.fn(async (_url: unknown, init?: RequestInit) => {
    const body = JSON.parse(String(init?.body));
    requests.push(body);
    const input = JSON.stringify(body.messages);
    return Response.json({ message: { content: input.includes("scope-expires-at-18:00") ? "Keep scope-expires-at-18:00; tests passed; next verify rollback." : "tests passed; next verify rollback." } });
  }));
  return requests;
}
const __jait_hook_437 = () => vi.unstubAllGlobals();
/*__jait_scope_open__*/{

try {
await (async()=>{

    const abort = new AbortController();
    const history: AgentMessage[] = [{ role: "system", content: "base" }, { role: "user", content: "old task" }, { role: "assistant", content: "x".repeat(18000) }, { role: "user", content: "current task" }];
    const before = structuredClone(history);
    vi.stubGlobal("fetch", vi.fn(async () => { abort.abort(); throw new DOMException("Aborted", "AbortError"); }));
    await __jait_rejected(0, pruneHistory(history, 2000, [], { summaryGenerator: removed => generateLLMConversationSummary(removed, llm, abort.signal) }));
    __jait_capture(1, (history), (before));
  
})();

} finally {
await __jait_hook_437();
}
}

break;
}
case "tailstatic_packages_gateway_src_tools_agent_loop_compaction_test_ts_144_3": {


const llm: LLMConfig = { backend: "ollama", openaiBaseUrl: "http://fixture.invalid/v1", openaiApiKey: "fixture", openaiModel: "fixture", contextWindow: 8000 };
function model() {
  const requests: any[] = [];
  vi.stubGlobal("fetch", vi.fn(async (_url: unknown, init?: RequestInit) => {
    const body = JSON.parse(String(init?.body));
    requests.push(body);
    const input = JSON.stringify(body.messages);
    return Response.json({ message: { content: input.includes("scope-expires-at-18:00") ? "Keep scope-expires-at-18:00; tests passed; next verify rollback." : "tests passed; next verify rollback." } });
  }));
  return requests;
}
const __jait_hook_437 = () => vi.unstubAllGlobals();
/*__jait_scope_open__*/{
function history(): AgentMessage[] {
    return [
      { role: "system", content: "base instructions" },
      { role: "user", content: "Verify authorized targets; preserve evidence" },
      { role: "system", content: "[active-turn-summary]scope-expires-at-18:00[/active-turn-summary]" },
      ...Array.from({ length: 38 }, (_, i): AgentMessage[] => [
        { role: "assistant", content: `Evidence ${i}`, tool_calls: [{ id: `c${i}`, type: "function", function: { name: "file_read", arguments: "{}" } }] },
        { role: "tool", tool_call_id: `c${i}`, content: `result-${i} ` + "x".repeat(400) },
      ]).flat(),
    ];
  }

try {
await (async()=>{

    const messages = history();
    const original = structuredClone(messages);
    await __jait_rejected(0, compactActiveTurnHistory(messages, [], 1000, { summaryGenerator: async () => { throw new Error("cancelled"); } }));
    __jait_capture(1, (messages), (original));
  
})();

} finally {
await __jait_hook_437();
}
}

break;
}
case "tailstatic_packages_gateway_src_tools_agent_loop_compaction_test_ts_150_3": {


const llm: LLMConfig = { backend: "ollama", openaiBaseUrl: "http://fixture.invalid/v1", openaiApiKey: "fixture", openaiModel: "fixture", contextWindow: 8000 };
function model() {
  const requests: any[] = [];
  vi.stubGlobal("fetch", vi.fn(async (_url: unknown, init?: RequestInit) => {
    const body = JSON.parse(String(init?.body));
    requests.push(body);
    const input = JSON.stringify(body.messages);
    return Response.json({ message: { content: input.includes("scope-expires-at-18:00") ? "Keep scope-expires-at-18:00; tests passed; next verify rollback." : "tests passed; next verify rollback." } });
  }));
  return requests;
}
const __jait_hook_437 = () => vi.unstubAllGlobals();
/*__jait_scope_open__*/{
function history(): AgentMessage[] {
    return [
      { role: "system", content: "base instructions" },
      { role: "user", content: "Verify authorized targets; preserve evidence" },
      { role: "system", content: "[active-turn-summary]scope-expires-at-18:00[/active-turn-summary]" },
      ...Array.from({ length: 38 }, (_, i): AgentMessage[] => [
        { role: "assistant", content: `Evidence ${i}`, tool_calls: [{ id: `c${i}`, type: "function", function: { name: "file_read", arguments: "{}" } }] },
        { role: "tool", tool_call_id: `c${i}`, content: `result-${i} ` + "x".repeat(400) },
      ]).flat(),
    ];
  }

try {
await (async()=>{

    vi.stubGlobal("fetch", vi.fn(async () => new Response("unavailable", { status: 503 })));
    const result = await generateLLMConversationSummary(history(), llm);
    __jait_capture(0, (result));
    __jait_capture(1, (result));
  
})();

} finally {
await __jait_hook_437();
}
}

break;
}
case "tailstatic_packages_gateway_src_tools_agent_loop_compaction_test_ts_157_3": {


const llm: LLMConfig = { backend: "ollama", openaiBaseUrl: "http://fixture.invalid/v1", openaiApiKey: "fixture", openaiModel: "fixture", contextWindow: 8000 };
function model() {
  const requests: any[] = [];
  vi.stubGlobal("fetch", vi.fn(async (_url: unknown, init?: RequestInit) => {
    const body = JSON.parse(String(init?.body));
    requests.push(body);
    const input = JSON.stringify(body.messages);
    return Response.json({ message: { content: input.includes("scope-expires-at-18:00") ? "Keep scope-expires-at-18:00; tests passed; next verify rollback." : "tests passed; next verify rollback." } });
  }));
  return requests;
}
const __jait_hook_437 = () => vi.unstubAllGlobals();
/*__jait_scope_open__*/{
function history(): AgentMessage[] {
    return [
      { role: "system", content: "base instructions" },
      { role: "user", content: "Verify authorized targets; preserve evidence" },
      { role: "system", content: "[active-turn-summary]scope-expires-at-18:00[/active-turn-summary]" },
      ...Array.from({ length: 38 }, (_, i): AgentMessage[] => [
        { role: "assistant", content: `Evidence ${i}`, tool_calls: [{ id: `c${i}`, type: "function", function: { name: "file_read", arguments: "{}" } }] },
        { role: "tool", tool_call_id: `c${i}`, content: `result-${i} ` + "x".repeat(400) },
      ]).flat(),
    ];
  }

try {
await (async()=>{

    // Reasoning models can consume the whole budget before emitting content, so
    // a capped-but-non-empty handoff must survive in both wire formats.
    for (const body of [
      { message: { content: "Objective: verify rollback. Next: re-run probe." }, done_reason: "length" },
      { choices: [{ message: { content: "Objective: verify rollback. Next: re-run probe." }, finish_reason: "length" }] },
    ]) {
      vi.stubGlobal("fetch", vi.fn(async () => Response.json(body)));
      const result = await generateLLMConversationSummary(history(), llm);
      __jait_capture(0, (result));
      __jait_capture(1, (result));
      __jait_capture(2, (result));
      __jait_capture(3, (result));
    }
  
})();

} finally {
await __jait_hook_437();
}
}

break;
}
case "tailstatic_packages_gateway_src_tools_agent_loop_compaction_test_ts_173_3": {


const llm: LLMConfig = { backend: "ollama", openaiBaseUrl: "http://fixture.invalid/v1", openaiApiKey: "fixture", openaiModel: "fixture", contextWindow: 8000 };
function model() {
  const requests: any[] = [];
  vi.stubGlobal("fetch", vi.fn(async (_url: unknown, init?: RequestInit) => {
    const body = JSON.parse(String(init?.body));
    requests.push(body);
    const input = JSON.stringify(body.messages);
    return Response.json({ message: { content: input.includes("scope-expires-at-18:00") ? "Keep scope-expires-at-18:00; tests passed; next verify rollback." : "tests passed; next verify rollback." } });
  }));
  return requests;
}
const __jait_hook_437 = () => vi.unstubAllGlobals();
/*__jait_scope_open__*/{
function history(): AgentMessage[] {
    return [
      { role: "system", content: "base instructions" },
      { role: "user", content: "Verify authorized targets; preserve evidence" },
      { role: "system", content: "[active-turn-summary]scope-expires-at-18:00[/active-turn-summary]" },
      ...Array.from({ length: 38 }, (_, i): AgentMessage[] => [
        { role: "assistant", content: `Evidence ${i}`, tool_calls: [{ id: `c${i}`, type: "function", function: { name: "file_read", arguments: "{}" } }] },
        { role: "tool", tool_call_id: `c${i}`, content: `result-${i} ` + "x".repeat(400) },
      ]).flat(),
    ];
  }

try {
await (async()=>{

    vi.stubGlobal("fetch", vi.fn(async () => Response.json({ message: { content: "   " }, done_reason: "length" })));
    const result = await generateLLMConversationSummary(history(), llm);
    __jait_capture(0, (result));
    __jait_capture(1, (result));
  
})();

} finally {
await __jait_hook_437();
}
}

break;
}
case "tailstatic_packages_gateway_src_tools_agent_loop_compaction_test_ts_180_3": {


const llm: LLMConfig = { backend: "ollama", openaiBaseUrl: "http://fixture.invalid/v1", openaiApiKey: "fixture", openaiModel: "fixture", contextWindow: 8000 };
function model() {
  const requests: any[] = [];
  vi.stubGlobal("fetch", vi.fn(async (_url: unknown, init?: RequestInit) => {
    const body = JSON.parse(String(init?.body));
    requests.push(body);
    const input = JSON.stringify(body.messages);
    return Response.json({ message: { content: input.includes("scope-expires-at-18:00") ? "Keep scope-expires-at-18:00; tests passed; next verify rollback." : "tests passed; next verify rollback." } });
  }));
  return requests;
}
const __jait_hook_437 = () => vi.unstubAllGlobals();
/*__jait_scope_open__*/{
function history(): AgentMessage[] {
    return [
      { role: "system", content: "base instructions" },
      { role: "user", content: "Verify authorized targets; preserve evidence" },
      { role: "system", content: "[active-turn-summary]scope-expires-at-18:00[/active-turn-summary]" },
      ...Array.from({ length: 38 }, (_, i): AgentMessage[] => [
        { role: "assistant", content: `Evidence ${i}`, tool_calls: [{ id: `c${i}`, type: "function", function: { name: "file_read", arguments: "{}" } }] },
        { role: "tool", tool_call_id: `c${i}`, content: `result-${i} ` + "x".repeat(400) },
      ]).flat(),
    ];
  }

try {
await (async()=>{

    // A budget above a model's output limit is refused, not clamped, so the
    // raised cap must not cost the model-written handoff outright.
    const budgets: unknown[] = [];
    vi.stubGlobal("fetch", vi.fn(async (_url: unknown, init?: RequestInit) => {
      const body = JSON.parse(String(init?.body));
      budgets.push(body.max_tokens);
      if (body.max_tokens === 8192) return new Response("max_tokens too large", { status: 400 });
      return Response.json({ choices: [{ message: { content: "Objective: verify rollback." }, finish_reason: "stop" }] });
    }));
    const result = await generateLLMConversationSummary(history(), { ...llm, backend: "openai", contextWindow: 32_000 });
    __jait_capture(0, (budgets));
    __jait_capture(1, (result));
    __jait_capture(2, (result));
  
})();

} finally {
await __jait_hook_437();
}
}

break;
}
default: throw new Error('unknown tailstatic fixture');
 }
 return __jait_observations;
}
