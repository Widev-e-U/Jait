// Translated fixture from packages/gateway/src/tools/web-tools.test.ts; expected literals are in tail_static.rs.
import { createWebFetchTool, createWebSearchTool } from "../../../../packages/gateway/src/tools/browser-tools.js";
import { createWebTool } from "../../../../packages/gateway/src/tools/core/web.js";
import { vi } from '../tailmock.ts';
import { createRequire as __jait_createRequire } from 'node:module';
import { observe as __jait_observe } from '../tailtransport.ts';
import { mkdir as __jait_mkdir } from 'node:fs/promises';
import { fileURLToPath as __jait_fileURLToPath } from 'node:url';
const __jait_original_url=new URL("../../../../packages/gateway/src/tools/web-tools.test.ts",import.meta.url).href;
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
case "tailstatic_packages_gateway_src_tools_web_tools_test_ts_9_3": {


const context = { sessionId: "web-tests", actionId: "web-action", projectRoot: "/project", requestedBy: "test" };
const fetch = vi.fn();
const __jait_hook_336 = () => { fetch.mockReset(); vi.stubGlobal("fetch", fetch); vi.stubEnv("WEB_FETCH_IGNORE_TLS_ERRORS", "false"); };
const __jait_hook_461 = () => { vi.unstubAllGlobals(); vi.unstubAllEnvs(); };
/*__jait_scope_open__*/{
await __jait_hook_336();
try {
await (async()=>{

    fetch.mockResolvedValue(new Response("Inventory fixture page", { headers: { "Content-Type": "text/plain" } }));
    __jait_capture(0, (await createWebFetchTool().execute({ url: "https://example.com/", maxBytes: 9 }, context)));
  
})();

} finally {
await __jait_hook_461();
}
}

break;
}
case "tailstatic_packages_gateway_src_tools_web_tools_test_ts_15_3_each0": {


const context = { sessionId: "web-tests", actionId: "web-action", projectRoot: "/project", requestedBy: "test" };
const fetch = vi.fn();
const __jait_hook_336 = () => { fetch.mockReset(); vi.stubGlobal("fetch", fetch); vi.stubEnv("WEB_FETCH_IGNORE_TLS_ERRORS", "false"); };
const __jait_hook_461 = () => { vi.unstubAllGlobals(); vi.unstubAllEnvs(); };
/*__jait_scope_open__*/{
/*__jait_scope_open__*/{
const url = "http://127.0.0.1/";
await __jait_hook_336();
try {
await (async()=>{

    await __jait_rejected(0, createWebFetchTool().execute({ url }, context));
    __jait_capture(1, (fetch.mock.calls));
  
})();

} finally {
await __jait_hook_461();
}
}
}

break;
}
case "tailstatic_packages_gateway_src_tools_web_tools_test_ts_15_3_each1": {


const context = { sessionId: "web-tests", actionId: "web-action", projectRoot: "/project", requestedBy: "test" };
const fetch = vi.fn();
const __jait_hook_336 = () => { fetch.mockReset(); vi.stubGlobal("fetch", fetch); vi.stubEnv("WEB_FETCH_IGNORE_TLS_ERRORS", "false"); };
const __jait_hook_461 = () => { vi.unstubAllGlobals(); vi.unstubAllEnvs(); };
/*__jait_scope_open__*/{
/*__jait_scope_open__*/{
const url = "http://169.254.169.254/";
await __jait_hook_336();
try {
await (async()=>{

    await __jait_rejected(0, createWebFetchTool().execute({ url }, context));
    __jait_capture(1, (fetch.mock.calls));
  
})();

} finally {
await __jait_hook_461();
}
}
}

break;
}
case "tailstatic_packages_gateway_src_tools_web_tools_test_ts_15_3_each2": {


const context = { sessionId: "web-tests", actionId: "web-action", projectRoot: "/project", requestedBy: "test" };
const fetch = vi.fn();
const __jait_hook_336 = () => { fetch.mockReset(); vi.stubGlobal("fetch", fetch); vi.stubEnv("WEB_FETCH_IGNORE_TLS_ERRORS", "false"); };
const __jait_hook_461 = () => { vi.unstubAllGlobals(); vi.unstubAllEnvs(); };
/*__jait_scope_open__*/{
/*__jait_scope_open__*/{
const url = "file:///etc/passwd";
await __jait_hook_336();
try {
await (async()=>{

    await __jait_rejected(0, createWebFetchTool().execute({ url }, context));
    __jait_capture(1, (fetch.mock.calls));
  
})();

} finally {
await __jait_hook_461();
}
}
}

break;
}
case "tailstatic_packages_gateway_src_tools_web_tools_test_ts_19_3": {


const context = { sessionId: "web-tests", actionId: "web-action", projectRoot: "/project", requestedBy: "test" };
const fetch = vi.fn();
const __jait_hook_336 = () => { fetch.mockReset(); vi.stubGlobal("fetch", fetch); vi.stubEnv("WEB_FETCH_IGNORE_TLS_ERRORS", "false"); };
const __jait_hook_461 = () => { vi.unstubAllGlobals(); vi.unstubAllEnvs(); };
/*__jait_scope_open__*/{
await __jait_hook_336();
try {
await (async()=>{

    fetch.mockResolvedValue(new Response("Unavailable", { status: 503 }));
    __jait_capture(0, (await createWebFetchTool().execute({ url: "https://example.com/" }, context)));
  
})();

} finally {
await __jait_hook_461();
}
}

break;
}
case "tailstatic_packages_gateway_src_tools_web_tools_test_ts_23_3": {


const context = { sessionId: "web-tests", actionId: "web-action", projectRoot: "/project", requestedBy: "test" };
const fetch = vi.fn();
const __jait_hook_336 = () => { fetch.mockReset(); vi.stubGlobal("fetch", fetch); vi.stubEnv("WEB_FETCH_IGNORE_TLS_ERRORS", "false"); };
const __jait_hook_461 = () => { vi.unstubAllGlobals(); vi.unstubAllEnvs(); };
/*__jait_scope_open__*/{
await __jait_hook_336();
try {
await (async()=>{

    fetch.mockRejectedValue(new Error("Network offline"));
    __jait_capture(0, (await createWebFetchTool().execute({ url: "https://example.com/" }, context)));
  
})();

} finally {
await __jait_hook_461();
}
}

break;
}
case "tailstatic_packages_gateway_src_tools_web_tools_test_ts_27_3": {


const context = { sessionId: "web-tests", actionId: "web-action", projectRoot: "/project", requestedBy: "test" };
const fetch = vi.fn();
const __jait_hook_336 = () => { fetch.mockReset(); vi.stubGlobal("fetch", fetch); vi.stubEnv("WEB_FETCH_IGNORE_TLS_ERRORS", "false"); };
const __jait_hook_461 = () => { vi.unstubAllGlobals(); vi.unstubAllEnvs(); };
/*__jait_scope_open__*/{
await __jait_hook_336();
try {
await (async()=>{

    __jait_capture(0, (await createWebFetchTool().execute({ url: "https://example.com/" }, { ...context, signal: AbortSignal.abort() })));
    __jait_capture(1, (fetch.mock.calls));
  
})();

} finally {
await __jait_hook_461();
}
}

break;
}
case "tailstatic_packages_gateway_src_tools_web_tools_test_ts_33_3_each0": {


const context = { sessionId: "web-tests", actionId: "web-action", projectRoot: "/project", requestedBy: "test" };
const fetch = vi.fn();
const __jait_hook_336 = () => { fetch.mockReset(); vi.stubGlobal("fetch", fetch); vi.stubEnv("WEB_FETCH_IGNORE_TLS_ERRORS", "false"); };
const __jait_hook_461 = () => { vi.unstubAllGlobals(); vi.unstubAllEnvs(); };
/*__jait_scope_open__*/{
/*__jait_scope_open__*/{
const provider = "brave";
const key = "BRAVE_API_KEY";
const status = 502;
const body = "<html>Bad gateway</html>";
await __jait_hook_336();
try {
await (async()=>{

    vi.stubEnv(key, "test-key");
    fetch.mockResolvedValue(new Response(body, { status }));

    const result = await createWebSearchTool().execute({ query: "asset inventory", provider }, context);

    __jait_capture(0, (result), ({
      ok: false,
      data: { provider, code: "upstream_http", status, query: "asset inventory", results: [] },
    }));
    __jait_capture(1, (result.message), (`HTTP ${status}`));
  
})();

} finally {
await __jait_hook_461();
}
}
}

break;
}
case "tailstatic_packages_gateway_src_tools_web_tools_test_ts_33_3_each1": {


const context = { sessionId: "web-tests", actionId: "web-action", projectRoot: "/project", requestedBy: "test" };
const fetch = vi.fn();
const __jait_hook_336 = () => { fetch.mockReset(); vi.stubGlobal("fetch", fetch); vi.stubEnv("WEB_FETCH_IGNORE_TLS_ERRORS", "false"); };
const __jait_hook_461 = () => { vi.unstubAllGlobals(); vi.unstubAllEnvs(); };
/*__jait_scope_open__*/{
/*__jait_scope_open__*/{
const provider = "perplexity";
const key = "PERPLEXITY_API_KEY";
const status = 429;
const body = '{"error":{"message":"Rate limit"}}';
await __jait_hook_336();
try {
await (async()=>{

    vi.stubEnv(key, "test-key");
    fetch.mockResolvedValue(new Response(body, { status }));

    const result = await createWebSearchTool().execute({ query: "asset inventory", provider }, context);

    __jait_capture(0, (result), ({
      ok: false,
      data: { provider, code: "upstream_http", status, query: "asset inventory", results: [] },
    }));
    __jait_capture(1, (result.message), (`HTTP ${status}`));
  
})();

} finally {
await __jait_hook_461();
}
}
}

break;
}
case "tailstatic_packages_gateway_src_tools_web_tools_test_ts_33_3_each2": {


const context = { sessionId: "web-tests", actionId: "web-action", projectRoot: "/project", requestedBy: "test" };
const fetch = vi.fn();
const __jait_hook_336 = () => { fetch.mockReset(); vi.stubGlobal("fetch", fetch); vi.stubEnv("WEB_FETCH_IGNORE_TLS_ERRORS", "false"); };
const __jait_hook_461 = () => { vi.unstubAllGlobals(); vi.unstubAllEnvs(); };
/*__jait_scope_open__*/{
/*__jait_scope_open__*/{
const provider = "grok";
const key = "XAI_API_KEY";
const status = 503;
const body = "Service unavailable";
await __jait_hook_336();
try {
await (async()=>{

    vi.stubEnv(key, "test-key");
    fetch.mockResolvedValue(new Response(body, { status }));

    const result = await createWebSearchTool().execute({ query: "asset inventory", provider }, context);

    __jait_capture(0, (result), ({
      ok: false,
      data: { provider, code: "upstream_http", status, query: "asset inventory", results: [] },
    }));
    __jait_capture(1, (result.message), (`HTTP ${status}`));
  
})();

} finally {
await __jait_hook_461();
}
}
}

break;
}
case "tailstatic_packages_gateway_src_tools_web_tools_test_ts_33_3_each3": {


const context = { sessionId: "web-tests", actionId: "web-action", projectRoot: "/project", requestedBy: "test" };
const fetch = vi.fn();
const __jait_hook_336 = () => { fetch.mockReset(); vi.stubGlobal("fetch", fetch); vi.stubEnv("WEB_FETCH_IGNORE_TLS_ERRORS", "false"); };
const __jait_hook_461 = () => { vi.unstubAllGlobals(); vi.unstubAllEnvs(); };
/*__jait_scope_open__*/{
/*__jait_scope_open__*/{
const provider = "gemini";
const key = "GEMINI_API_KEY";
const status = 403;
const body = '{"error":{"message":"Forbidden"}}';
await __jait_hook_336();
try {
await (async()=>{

    vi.stubEnv(key, "test-key");
    fetch.mockResolvedValue(new Response(body, { status }));

    const result = await createWebSearchTool().execute({ query: "asset inventory", provider }, context);

    __jait_capture(0, (result), ({
      ok: false,
      data: { provider, code: "upstream_http", status, query: "asset inventory", results: [] },
    }));
    __jait_capture(1, (result.message), (`HTTP ${status}`));
  
})();

} finally {
await __jait_hook_461();
}
}
}

break;
}
case "tailstatic_packages_gateway_src_tools_web_tools_test_ts_33_3_each4": {


const context = { sessionId: "web-tests", actionId: "web-action", projectRoot: "/project", requestedBy: "test" };
const fetch = vi.fn();
const __jait_hook_336 = () => { fetch.mockReset(); vi.stubGlobal("fetch", fetch); vi.stubEnv("WEB_FETCH_IGNORE_TLS_ERRORS", "false"); };
const __jait_hook_461 = () => { vi.unstubAllGlobals(); vi.unstubAllEnvs(); };
/*__jait_scope_open__*/{
/*__jait_scope_open__*/{
const provider = "kimi";
const key = "MOONSHOT_API_KEY";
const status = 401;
const body = '{"error":{"message":"Unauthorized"}}';
await __jait_hook_336();
try {
await (async()=>{

    vi.stubEnv(key, "test-key");
    fetch.mockResolvedValue(new Response(body, { status }));

    const result = await createWebSearchTool().execute({ query: "asset inventory", provider }, context);

    __jait_capture(0, (result), ({
      ok: false,
      data: { provider, code: "upstream_http", status, query: "asset inventory", results: [] },
    }));
    __jait_capture(1, (result.message), (`HTTP ${status}`));
  
})();

} finally {
await __jait_hook_461();
}
}
}

break;
}
case "tailstatic_packages_gateway_src_tools_web_tools_test_ts_51_3": {


const context = { sessionId: "web-tests", actionId: "web-action", projectRoot: "/project", requestedBy: "test" };
const fetch = vi.fn();
const __jait_hook_336 = () => { fetch.mockReset(); vi.stubGlobal("fetch", fetch); vi.stubEnv("WEB_FETCH_IGNORE_TLS_ERRORS", "false"); };
const __jait_hook_461 = () => { vi.unstubAllGlobals(); vi.unstubAllEnvs(); };
/*__jait_scope_open__*/{
await __jait_hook_336();
try {
await (async()=>{

    for (const key of ["GEMINI_API_KEY", "OPENAI_API_KEY"]) vi.stubEnv(key, "");
    const result = await createWebSearchTool().execute({ query: "asset inventory", provider: "gemini" }, context);
    __jait_capture(0, (result));
    __jait_capture(1, (result.message));
    __jait_capture(2, (result.message));
    __jait_capture(3, (fetch.mock.calls));
  
})();

} finally {
await __jait_hook_461();
}
}

break;
}
case "tailstatic_packages_gateway_src_tools_web_tools_test_ts_59_3": {


const context = { sessionId: "web-tests", actionId: "web-action", projectRoot: "/project", requestedBy: "test" };
const fetch = vi.fn();
const __jait_hook_336 = () => { fetch.mockReset(); vi.stubGlobal("fetch", fetch); vi.stubEnv("WEB_FETCH_IGNORE_TLS_ERRORS", "false"); };
const __jait_hook_461 = () => { vi.unstubAllGlobals(); vi.unstubAllEnvs(); };
/*__jait_scope_open__*/{
await __jait_hook_336();
try {
await (async()=>{

    __jait_capture(0, (await createWebSearchTool().execute({ query: "asset inventory" }, { ...context, signal: AbortSignal.abort() })));
    __jait_capture(1, (fetch.mock.calls));
  
})();

} finally {
await __jait_hook_461();
}
}

break;
}
case "tailstatic_packages_gateway_src_tools_web_tools_test_ts_65_3": {


const context = { sessionId: "web-tests", actionId: "web-action", projectRoot: "/project", requestedBy: "test" };
const fetch = vi.fn();
const __jait_hook_336 = () => { fetch.mockReset(); vi.stubGlobal("fetch", fetch); vi.stubEnv("WEB_FETCH_IGNORE_TLS_ERRORS", "false"); };
const __jait_hook_461 = () => { vi.unstubAllGlobals(); vi.unstubAllEnvs(); };
/*__jait_scope_open__*/{
await __jait_hook_336();
try {
await (async()=>{

    fetch.mockResolvedValue(new Response("Inventory ready"));
    __jait_capture(0, (await createWebTool().execute({ url: "https://example.com/" }, context)));
  
})();

} finally {
await __jait_hook_461();
}
}

break;
}
case "tailstatic_packages_gateway_src_tools_web_tools_test_ts_69_3": {


const context = { sessionId: "web-tests", actionId: "web-action", projectRoot: "/project", requestedBy: "test" };
const fetch = vi.fn();
const __jait_hook_336 = () => { fetch.mockReset(); vi.stubGlobal("fetch", fetch); vi.stubEnv("WEB_FETCH_IGNORE_TLS_ERRORS", "false"); };
const __jait_hook_461 = () => { vi.unstubAllGlobals(); vi.unstubAllEnvs(); };
/*__jait_scope_open__*/{
await __jait_hook_336();
try {
await (async()=>{

    __jait_capture(0, ((await createWebTool().execute({}, context)).ok));
    __jait_capture(1, (fetch.mock.calls));
  
})();

} finally {
await __jait_hook_461();
}
}

break;
}
default: throw new Error('unknown tailstatic fixture');
 }
 return __jait_observations;
}
