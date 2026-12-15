// Translated fixture from packages/gateway/src/tools/preview-tools.test.ts; expected literals are in tail_static.rs.
import { createPreviewInspectTool, createPreviewOpenTool, createPreviewRestartTool } from "../../../../packages/gateway/src/tools/preview-tools.js";
import type { ToolContext } from "../../../../packages/gateway/src/tools/contracts.js";
import { buildToolSchemas, buildTieredToolSchemas } from "../../../../packages/gateway/src/tools/agent-loop.js";
import { createToolRegistry } from "../../../../packages/gateway/src/tools/index.js";
import { BrowserProfileRequest } from "../../../../packages/gateway/src/services/browser-profiles.js";
import { SurfaceRegistry } from "../../../../packages/gateway/src/surfaces/registry.js";
import { vi } from '../tailmock.ts';
import { createRequire as __jait_createRequire } from 'node:module';
import { observe as __jait_observe } from '../tailtransport.ts';
import { mkdir as __jait_mkdir } from 'node:fs/promises';
import { fileURLToPath as __jait_fileURLToPath } from 'node:url';
const __jait_original_url=new URL("../../../../packages/gateway/src/tools/preview-tools.test.ts",import.meta.url).href;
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
case "tailstatic_packages_gateway_src_tools_preview_tools_test_ts_10_3": {


/*__jait_scope_open__*/{

try {
await (async()=>{

    const tools = createToolRegistry(new SurfaceRegistry());
    const schemas = buildToolSchemas(tools);
    const names = new Set(schemas.map((schema) => schema.function.name));

    __jait_capture(0, (names.has("browser_open")));
    __jait_capture(1, (names.has("browser_inspect")));
    __jait_captureType(2, (tools.get("browser.inspect")));
    __jait_capture(3, (names.has("browser_status")));
    __jait_captureType(4, (tools.get("browser.status")));
    __jait_capture(5, (tools.rankSearch("browser preview session startup", { limit: 1 })[0]?.tool.name));
    __jait_capture(6, (names.has("preview_open")));
    __jait_captureType(7, (tools.get("preview.open")));
    __jait_capture(8, (tools.list().some(tool => tool.name.startsWith("preview."))));
    __jait_capture(9, (names.has("preview_start")));
    const resumed = buildTieredToolSchemas(tools, undefined, { activatedToolNames: ["preview.open"] });
    __jait_capture(10, (resumed.some(schema => schema.function.name === "browser_open")));
    __jait_capture(11, (resumed.some(schema => schema.function.name === "preview_open")));
    __jait_capture(12, (tools.isExecutable("browser.open", new Set(["preview.open"]))));
    __jait_capture(13, (tools.isExecutable("preview.open", new Set(["browser.open"]))));
    __jait_capture(14, (tools.isExecutable("browser.open", new Set(["browser.inspect"]))));
    __jait_capture(15, (tools.isExecutable("browser.inspect", new Set(["browser.open"]))));
    const inspected = buildTieredToolSchemas(tools, undefined, { activatedToolNames: ["browser.inspect"] });
    __jait_capture(16, (inspected.some(schema => schema.function.name === "browser_open")));
    __jait_capture(17, (inspected.some(schema => schema.function.name === "browser_inspect")));

})();

} finally {

}
}

break;
}
case "tailstatic_packages_gateway_src_tools_preview_tools_test_ts_37_3": {


/*__jait_scope_open__*/{

try {
await (async()=>{

    const registry = new SurfaceRegistry();
    const surface = { id: "browser-owned", type: "browser", state: "running", sessionId: "owned",
      getLiveViewInfo: () => ({ novncUrl: "live" }),
      navigate: vi.fn().mockResolvedValue({ url: "https://example.com/path", title: "Example", text: "Loaded", elements: [] }) };
    vi.spyOn(registry, "getSurface").mockReturnValue(undefined);
    const start = vi.spyOn(registry, "startSurface").mockResolvedValue(surface as any);
    const tools = createToolRegistry(registry);
    const context: ToolContext = { sessionId: "owned", userId: "owner", actionId: "action", projectRoot: "/project", requestedBy: "assistant" };
    __jait_capture(0, (tools.get("browser.open")?.parameters.required ?? []));
    __jait_capture(1, ((await tools.execute("browser.open", { url: "about:blank" }, context)).ok));
    __jait_capture(2, (start.mock.calls));
    __jait_capture(3, ((await tools.execute("browser.open", { url: "https://example.com/path" }, context)).ok));
    __jait_capture(4, (start.mock.calls), (["browser","browser-owned",{
      sessionId: "owned", projectRoot: "/project", userId: "owner", requireLiveView: true,
      browserProfile: new BrowserProfileRequest("owner", "agents"),
    }]));
    __jait_capture(5, (surface.navigate.mock.calls));
    __jait_capture(6, ((await tools.execute("browser.open", { url: "https://example.com/path" }, { ...context, sessionId: "" })).ok));

})();

} finally {

}
}

break;
}
case "tailstatic_packages_gateway_src_tools_preview_tools_test_ts_58_3": {


/*__jait_scope_open__*/{

try {
await (async()=>{

    const sendUICommand = vi.fn();
    const broadcast = vi.fn();
    const set = vi.fn();
    const mockSession = {
      id: "preview-session-123",
      sessionId: "session-123",
      status: "ready",
      url: "http://127.0.0.1:5173/",
      target: "3000",
      mode: "local",
      logs: [],
      browserEvents: [],
    };
    const previewService = {
      start: vi.fn().mockResolvedValue(mockSession),
    };
    const tool = createPreviewOpenTool(
      { sendUICommand, broadcast } as any,
      { set } as any,
      previewService as any,
    );

    const context: ToolContext = {
      sessionId: "session-123",
      actionId: "action-123",
      projectRoot: "/project/app",
      requestedBy: "assistant",
    };

    const result = await tool.execute({ target: "3000" }, context);

    __jait_capture(0, (result.ok));
    __jait_capture(1, (previewService.start.mock.calls));
    __jait_capture(2, (sendUICommand.mock.calls));
    __jait_capture(3, (broadcast.mock.calls));
    __jait_capture(4, (set.mock.calls));

})();

} finally {

}
}

break;
}
case "tailstatic_packages_gateway_src_tools_preview_tools_test_ts_129_3": {


/*__jait_scope_open__*/{

try {
await (async()=>{

    const sendUICommand = vi.fn();
    const broadcast = vi.fn();
    const set = vi.fn();
    const previewService = {
      start: vi.fn().mockResolvedValue({
        status: "ready",
        url: "http://127.0.0.1:8765/",
        target: "8765",
        mode: "url",
      }),
    };
    const tool = createPreviewOpenTool(
      { sendUICommand, broadcast } as any,
      { set } as any,
      previewService as any,
    );

    const context: ToolContext = {
      sessionId: "mcp-session",
      actionId: "action-456",
      projectRoot: "/project/mcp",
      requestedBy: "mcp-client",
    };

    const result = await tool.execute({ target: "8765" }, context);

    __jait_capture(0, (result.ok));
    __jait_capture(1, (previewService.start.mock.calls));
    __jait_capture(2, (sendUICommand.mock.calls));
    __jait_capture(3, (broadcast.mock.calls));
    __jait_capture(4, (set.mock.calls));

})();

} finally {

}
}

break;
}
case "tailstatic_packages_gateway_src_tools_preview_tools_test_ts_185_3": {


/*__jait_scope_open__*/{

try {
await (async()=>{

    const sendUICommand = vi.fn();
    const broadcast = vi.fn();
    const set = vi.fn();
    const previewService = {
      start: vi.fn().mockResolvedValue({
        id: "preview-session-999",
        sessionId: "session-999",
        status: "ready",
        url: "/api/dev-proxy/4173/",
        mode: "local",
      }),
    };
    const tool = createPreviewOpenTool(
      { sendUICommand, broadcast } as any,
      { set } as any,
      previewService as any,
    );

    const context: ToolContext = {
      sessionId: "session-999",
      actionId: "action-999",
      projectRoot: "/project/live",
      requestedBy: "assistant",
      userId: "user-999",
    };

    const result = await tool.execute({ projectRoot: "/project/live" }, context);

    __jait_capture(0, (result.ok));

})();

} finally {

}
}

break;
}
case "tailstatic_packages_gateway_src_tools_preview_tools_test_ts_217_3": {


/*__jait_scope_open__*/{

try {
await (async()=>{

    const sendUICommand = vi.fn();
    const broadcast = vi.fn();
    const set = vi.fn();
    const previewService = {
      start: vi.fn().mockResolvedValue({
        id: "preview-session-error",
        sessionId: "session-error",
        status: "error",
        url: null,
        target: "3000",
        mode: "local",
        lastError: "Preview server did not become ready",
        logs: [],
        browserEvents: [],
      }),
    };
    const tool = createPreviewOpenTool(
      { sendUICommand, broadcast } as any,
      { set } as any,
      previewService as any,
    );

    const result = await tool.execute({ target: "3000" }, {
      sessionId: "session-error",
      actionId: "action-error",
      projectRoot: "/project/error",
      requestedBy: "assistant",
      userId: "user-error",
    });

    __jait_capture(0, (result.ok));
    __jait_capture(1, (result.message));
    __jait_capture(2, (sendUICommand.mock.calls));
    __jait_capture(3, (broadcast.mock.calls));
    __jait_capture(4, (set.mock.calls));

})();

} finally {

}
}

break;
}
case "tailstatic_packages_gateway_src_tools_preview_tools_test_ts_279_3": {


/*__jait_scope_open__*/{

try {
await (async()=>{

    const sendUICommand = vi.fn();
    const broadcast = vi.fn();
    const set = vi.fn();
    const syncPreviewSession = vi.fn();
    const previewService = {
      start: vi.fn().mockResolvedValue({
        id: "preview-session-error",
        sessionId: "session-error",
        status: "error",
        url: null,
        target: "3000",
        mode: "local",
        lastError: "Preview server did not become ready",
        logs: [],
        browserEvents: [],
      }),
    };
    const tool = createPreviewOpenTool(
      { sendUICommand, broadcast } as any,
      { set } as any,
      previewService as any,
      { syncPreviewSession } as any,
    );

    const result = await tool.execute({ target: "3000" }, {
      sessionId: "session-error",
      actionId: "action-error",
      projectRoot: "/project/error",
      requestedBy: "assistant",
      userId: "user-error",
    });

    __jait_capture(0, (result.ok));
    __jait_capture(1, (result.message));
    __jait_capture(2, (sendUICommand.mock.calls));
    __jait_capture(3, (syncPreviewSession.mock.calls));
    __jait_capture(4, (broadcast.mock.calls));
    __jait_capture(5, (set.mock.calls));

})();

} finally {

}
}

break;
}
case "tailstatic_packages_gateway_src_tools_preview_tools_test_ts_346_3": {


/*__jait_scope_open__*/{

try {
await (async()=>{

    const previewService = {
      get: vi.fn().mockReturnValue({ browserId: "preview-browser-session-1" }),
      assertAgentControl: vi.fn(),
      inspect: vi.fn().mockResolvedValue({
        status: "ready",
        url: "/api/dev-proxy/4173/",
        logs: [{ id: 1, stream: "system", text: "ready", timestamp: "2026-03-27T00:00:00.000Z" }],
        browserEvents: [
          { type: "console", text: "ready" },
          { type: "pageerror", text: "boom" },
          { type: "response", status: 500, url: "http://127.0.0.1:4173/api" },
        ],
        screenshot: "base64-image",
        page: { title: "Preview App" },
        snapshot: "Title: Preview App",
      }),
    };
    const tool = createPreviewInspectTool(previewService as any);

    const result = await tool.execute({}, {
      sessionId: "session-1",
      actionId: "action-1",
      projectRoot: "/project/app",
      requestedBy: "assistant",
    });

    __jait_capture(0, (result.ok));
    __jait_capture(1, (result.message));
    __jait_capture(2, (result.message));
    __jait_capture(3, (result.data));

})();

} finally {

}
}

break;
}
case "tailstatic_packages_gateway_src_tools_preview_tools_test_ts_385_3": {


/*__jait_scope_open__*/{

try {
await (async()=>{

    const previewService = {
      get: vi.fn().mockReturnValue({ browserId: "preview-browser-session-1" }),
      assertAgentControl: vi.fn(),
      inspect: vi.fn().mockResolvedValue({
        status: "ready",
        url: "/api/dev-proxy/4173/",
        logs: [],
        browserEvents: [],
        screenshot: "base64-image",
        page: null,
        snapshot: null,
      }),
    };
    const tool = createPreviewInspectTool(previewService as any);

    const result = await tool.execute({ screenshot: true }, {
      sessionId: "session-1",
      actionId: "action-1",
      projectRoot: "/project/app",
      requestedBy: "assistant",
    });

    __jait_capture(0, (result.ok));
    __jait_capture(1, (result.message));
    __jait_capture(2, (result.data));

})();

} finally {

}
}

break;
}
case "tailstatic_packages_gateway_src_tools_preview_tools_test_ts_417_3": {


/*__jait_scope_open__*/{

try {
await (async()=>{

    const restartedSession = {
      id: "preview-session-1",
      sessionId: "session-1",
      projectRoot: "/project/app",
      target: "http://127.0.0.1:5173/",
      status: "ready",
      url: "/noVNC/vnc_lite.html?path=api/live-view/38345/websockify",
      mode: "url",
      logs: [],
      browserEvents: [],
    };
    const previewService = {
      restart: vi.fn().mockResolvedValue(restartedSession),
    };
    const tool = createPreviewRestartTool(
      previewService as any,
    );

    const result = await tool.execute({}, {
      sessionId: "session-1",
      actionId: "action-1",
      projectRoot: "/project/app",
      requestedBy: "assistant",
      userId: "user-1",
    });

    __jait_capture(0, (result.ok));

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
