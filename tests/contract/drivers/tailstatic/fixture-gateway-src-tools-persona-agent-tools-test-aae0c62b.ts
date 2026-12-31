// Translated fixture from packages/gateway/src/tools/persona-agent-tools.test.ts; expected literals are in tail_static.rs.
import { migrateDatabase, openDatabase } from "../../../../packages/gateway/src/db/index.js";
import { ThreadService } from "../../../../packages/gateway/src/services/threads.js";
import { createPersonaAgentTool, createPersonaAgentInspectTool } from "../../../../packages/gateway/src/tools/persona-agent-tools.js";
import { ToolRegistry } from "../../../../packages/gateway/src/tools/registry.js";
import type { ToolContext } from "../../../../packages/gateway/src/tools/contracts.js";
import { ASK_MODE_TOOLS, MUTATING_TOOLS } from "../../../../packages/gateway/src/tools/chat-modes.js";
import { createRequire as __jait_createRequire } from 'node:module';
import { observe as __jait_observe } from '../tailtransport.ts';
import { mkdir as __jait_mkdir } from 'node:fs/promises';
import { fileURLToPath as __jait_fileURLToPath } from 'node:url';
const __jait_original_url=new URL("../../../../packages/gateway/src/tools/persona-agent-tools.test.ts",import.meta.url).href;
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
case "tailstatic_packages_gateway_src_tools_persona_agent_tools_test_ts_41_3": {


const owner: ToolContext = { userId: "owner", sessionId: "chat", actionId: "test", requestedBy: "agent", projectRoot: "/tmp" };
/*__jait_scope_open__*/{
let opened: Awaited<ReturnType<typeof openDatabase>>;
let service: ThreadService;
let registry: ToolRegistry;
const create = async (r: ToolRegistry, name: string) => {
    const result = await r.execute("agent.profiles", { action: "create", profile: { name, providerId: "codex", role: "Developer", skillIds: ["coding"], usesAllSkills: false, allowedTools: ["todo"] } }, owner);
    __jait_capture(0, (result.ok));
    return (result.data as any).agent;
  };
const __jait_hook_786 = async () => {
    opened = await openDatabase(":memory:");
    migrateDatabase(opened.sqlite);
    service = new ThreadService(opened.db);
    registry = new ToolRegistry();
    const deps = { threadService: service, providerAvailable: (id: string) => id === "codex" };
    registry.register(createPersonaAgentTool(deps));
    registry.register(createPersonaAgentInspectTool(deps));
  };
const __jait_hook_1188 = () => opened.sqlite.close();
await __jait_hook_786();
try {
await (async()=>{

    const agent = await create(registry, "Developer");
    const changed = await registry.execute("agent.profiles", { action: "update", id: agent.id, profile: { paused: true } }, owner);
    __jait_capture(1, (changed.ok));
    __jait_capture(2, (service.getPersonaAgent(agent.id, "owner")));
    const listed = await registry.execute("agent.profiles.inspect", { action: "list" }, owner);
    __jait_capture(3, ((listed.data as any).agents));

})();

} finally {
await __jait_hook_1188();
}
}

break;
}
case "tailstatic_packages_gateway_src_tools_persona_agent_tools_test_ts_37_3": {


const owner: ToolContext = { userId: "owner", sessionId: "chat", actionId: "test", requestedBy: "agent", projectRoot: "/tmp" };
/*__jait_scope_open__*/{
let opened: Awaited<ReturnType<typeof openDatabase>>;
let service: ThreadService;
let registry: ToolRegistry;
const create = async (r: ToolRegistry, name: string) => {
    const result = await r.execute("agent.profiles", { action: "create", profile: { name, providerId: "codex", role: "Developer", skillIds: ["coding"] } }, owner);
    __jait_capture(0, (result.ok));
    return (result.data as any).agent;
  };
const __jait_hook_736 = async () => {
    opened = await openDatabase(":memory:");
    migrateDatabase(opened.sqlite);
    service = new ThreadService(opened.db);
    registry = new ToolRegistry();
    const deps = { threadService: service, providerAvailable: (id: string) => id === "codex" };
    registry.register(createPersonaAgentTool(deps));
    registry.register(createPersonaAgentInspectTool(deps));
  };
const __jait_hook_1138 = () => opened.sqlite.close();
await __jait_hook_736();
try {
await (async()=>{

    const { id } = await create(registry, "Developer");
    const insert = opened.sqlite.prepare("INSERT INTO agent_check_history(user_id,agent_id,outcome) VALUES(?,?,?)");
    for (let at = 0; at < 12; at++) {
      insert.run("owner", id, JSON.stringify({ at, trigger: "gateway startup", status: "idle" }));
    }
    insert.run("other", id, JSON.stringify({ at: 12, status: "private" }));
    const inspect = { action: "get", id };
    const result = await registry.execute("agent.profiles.inspect", inspect, owner);
    __jait_capture(1, (result.ok));
    const { agent } = result.data as { agent: { checkHistory: { at: number }[] } };
    __jait_capture(2, (agent.checkHistory.map(row => row.at)));
    const foreign = await registry.execute("agent.profiles.inspect", inspect, { ...owner, userId: "other" });
    __jait_capture(3, (foreign.ok));
    __jait_capture(4, (foreign.message));
    __jait_capture(5, (foreign.data));
    __jait_capture(6, (JSON.stringify(foreign.data)));
    const listed = await registry.execute("agent.profiles.inspect", { action: "list" }, owner);
    __jait_capture(7, (JSON.stringify(listed.data)));
    service.savePersonaAgent("owner", { ...service.getPersonaAgent(id, "owner"), checkHistory: [{ at: 99 }] });
    __jait_capture(8, (service.getPersonaAgent(id, "owner")));

})();

} finally {
await __jait_hook_1138();
}
}

break;
}
case "tailstatic_packages_gateway_src_tools_persona_agent_tools_test_ts_59_3": {


const owner: ToolContext = { userId: "owner", sessionId: "chat", actionId: "test", requestedBy: "agent", projectRoot: "/tmp" };
/*__jait_scope_open__*/{
let opened: Awaited<ReturnType<typeof openDatabase>>;
let service: ThreadService;
let registry: ToolRegistry;
const create = async (r: ToolRegistry, name: string) => {
    const result = await r.execute("agent.profiles", { action: "create", profile: { name, providerId: "codex", role: "Developer", skillIds: ["coding"] } }, owner);
    __jait_capture(0, (result.ok));
    return (result.data as any).agent;
  };
const __jait_hook_736 = async () => {
    opened = await openDatabase(":memory:");
    migrateDatabase(opened.sqlite);
    service = new ThreadService(opened.db);
    registry = new ToolRegistry();
    const deps = { threadService: service, providerAvailable: (id: string) => id === "codex" };
    registry.register(createPersonaAgentTool(deps));
    registry.register(createPersonaAgentInspectTool(deps));
  };
const __jait_hook_1138 = () => opened.sqlite.close();
await __jait_hook_736();
try {
await (async()=>{

    const agent = await create(registry, "Developer");
    for (const action of ["get", "update", "delete"]) {
      const result = await registry.execute("agent.profiles", { action, id: agent.id, profile: { name: "stolen" } }, { ...owner, userId: "other" });
      __jait_capture(1, (result.ok));
    }
    __jait_capture(2, ((await registry.execute("agent.profiles.inspect", { action: "list" }, { ...owner, userId: undefined })).ok));
    for (const profile of [{ providerId: "missing" }, { schedule: { kind: "cron", cron: "" } }, { notificationEvents: ["arbitrary"] }, { tasks: [{ id: "task", name: "Task", cron: "* * * * *" }] }]) {
      const result = await registry.execute("agent.profiles", { action: "update", id: agent.id, profile }, owner);
      __jait_capture(3, (result.ok));
    }
    __jait_capture(4, (service.getPersonaAgent(agent.id, "owner")?.name));
  
})();

} finally {
await __jait_hook_1138();
}
}

break;
}
case "tailstatic_packages_gateway_src_tools_persona_agent_tools_test_ts_72_3": {


const owner: ToolContext = { userId: "owner", sessionId: "chat", actionId: "test", requestedBy: "agent", projectRoot: "/tmp" };
/*__jait_scope_open__*/{
let opened: Awaited<ReturnType<typeof openDatabase>>;
let service: ThreadService;
let registry: ToolRegistry;
const create = async (r: ToolRegistry, name: string) => {
    const result = await r.execute("agent.profiles", { action: "create", profile: { name, providerId: "codex", role: "Developer", skillIds: ["coding"] } }, owner);
    __jait_capture(0, (result.ok));
    return (result.data as any).agent;
  };
const __jait_hook_736 = async () => {
    opened = await openDatabase(":memory:");
    migrateDatabase(opened.sqlite);
    service = new ThreadService(opened.db);
    registry = new ToolRegistry();
    const deps = { threadService: service, providerAvailable: (id: string) => id === "codex" };
    registry.register(createPersonaAgentTool(deps));
    registry.register(createPersonaAgentInspectTool(deps));
  };
const __jait_hook_1138 = () => opened.sqlite.close();
await __jait_hook_736();
try {
await (async()=>{

    const lead = await create(registry, "Lead");
    const worker = await create(registry, "Worker");
    const setManager = (id: string, reportsToId: string | null) => registry.execute("agent.profiles", { action: "update", id, profile: { reportsToId } }, owner);
    __jait_capture(1, ((await setManager(worker.id, lead.id)).ok));
    __jait_capture(2, ((await setManager(lead.id, worker.id)).ok));
    __jait_capture(3, ((await setManager(worker.id, worker.id)).ok));
    __jait_capture(4, ((await setManager(worker.id, null)).ok));
    await setManager(worker.id, lead.id);
    const thread = service.create({ title: "Work", providerId: "codex", userId: "owner", personaAgentId: lead.id });
    __jait_capture(5, ((await registry.execute("agent.profiles", { action: "delete", id: lead.id }, owner)).ok));
    __jait_captureType(6, (service.getPersonaAgent(worker.id, "owner")?.reportsToId));
    __jait_captureType(7, (service.getById(thread.id)?.personaAgentId));
  
})();

} finally {
await __jait_hook_1138();
}
}

break;
}
case "tailstatic_packages_gateway_src_tools_persona_agent_tools_test_ts_86_3": {


const owner: ToolContext = { userId: "owner", sessionId: "chat", actionId: "test", requestedBy: "agent", projectRoot: "/tmp" };
/*__jait_scope_open__*/{
let opened: Awaited<ReturnType<typeof openDatabase>>;
let service: ThreadService;
let registry: ToolRegistry;
const create = async (r: ToolRegistry, name: string) => {
    const result = await r.execute("agent.profiles", { action: "create", profile: { name, providerId: "codex", role: "Developer", skillIds: ["coding"] } }, owner);
    __jait_capture(0, (result.ok));
    return (result.data as any).agent;
  };
const __jait_hook_736 = async () => {
    opened = await openDatabase(":memory:");
    migrateDatabase(opened.sqlite);
    service = new ThreadService(opened.db);
    registry = new ToolRegistry();
    const deps = { threadService: service, providerAvailable: (id: string) => id === "codex" };
    registry.register(createPersonaAgentTool(deps));
    registry.register(createPersonaAgentInspectTool(deps));
  };
const __jait_hook_1138 = () => opened.sqlite.close();
await __jait_hook_736();
try {
await (async()=>{

    __jait_capture(1, (ASK_MODE_TOOLS.has("agent.profiles.inspect")));
    __jait_capture(2, (ASK_MODE_TOOLS.has("agent.profiles")));
    __jait_capture(3, (MUTATING_TOOLS.has("agent.profiles")));
    __jait_capture(4, ((await registry.execute("agent.profiles.inspect", { action: "delete", id: "x" }, owner)).ok));
  
})();

} finally {
await __jait_hook_1138();
}
}

break;
}
default: throw new Error('unknown tailstatic fixture');
 }
 return __jait_observations;
}
