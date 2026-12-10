// Translated fixture from packages/gateway/src/voice-assistant/handoff.test.ts; expected literals are in tail_static.rs.









import { vi } from '../tailmock.ts';
import { createRequire as __jait_createRequire } from 'node:module';
import { observe as __jait_observe } from '../tailtransport.ts';
import { mkdir as __jait_mkdir } from 'node:fs/promises';
import { fileURLToPath as __jait_fileURLToPath } from 'node:url';
const __jait_original_url=new URL("../../../../packages/gateway/src/voice-assistant/handoff.test.ts",import.meta.url).href;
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
case "tailstatic_packages_gateway_src_voice_assistant_handoff_test_ts_28_3": {
const fakes = vi.hoisted(() => ({ sockets: [] as any[] }));
await vi.mock(Bun.resolveSync("ws", __jait_original_dir), async () => {
  const { EventEmitter } = await import("node:events");
  class Socket extends EventEmitter {
    static OPEN = 1;
    readyState = 1;
    sent: any[] = [];
    constructor(readonly url?: string) { super(); fakes.sockets.push(this); }
    send(data: string) { this.sent.push(JSON.parse(data)); }
    close() { this.readyState = 3; }
  }
  class Server extends EventEmitter { handleUpgrade() {} }
  return { WebSocket: Socket, WebSocketServer: Server };
});
const { WebSocket } = await import((typeof Bun!=="undefined"?Bun.resolveSync("ws",__jait_original_dir):__jait_require.resolve("ws/package.json").replace(/package\.json$/,"wrapper.mjs")));
const { openDatabase, migrateDatabase } = await import("../../../../packages/gateway/src/db/index.js");
const { messages } = await import("../../../../packages/gateway/src/db/schema.js");
const { SessionService } = await import("../../../../packages/gateway/src/services/sessions.js");
const { UserService } = await import("../../../../packages/gateway/src/services/users.js");
const { loadConfig } = await import("../../../../packages/gateway/src/config.js");
const { VoiceAssistantService } = await import("../../../../packages/gateway/src/voice-assistant/service.js");
const { ToolRegistry } = await import("../../../../packages/gateway/src/tools/registry.js");
const { createHomeAssistantAssistTool } = await import("../../../../packages/gateway/src/tools/homeassistant-tools.js");
/*__jait_scope_open__*/{

try {
await (async()=>{

    fakes.sockets.length = 0;
    const service = new VoiceAssistantService({
      config: { ...loadConfig(), openaiApiKey: "test-key" },
      verifyToken: async () => ({ id: "user", username: "Alice" }),
    });
    const client = new (WebSocket as any)();
    await (service as any).handleConnection(client, { url: "/ws/voice-assistant?token=test", headers: { host: "localhost" } });
    const upstream = fakes.sockets[1];
    upstream.emit("message", JSON.stringify({ type: "session.updated" }));
    __jait_capture(0, (upstream.sent));
    client.emit("message", JSON.stringify({ type: "wake_idle" }));
    client.emit("message", JSON.stringify({ type: "wake_idle" }));
    __jait_capture(1, (upstream.sent));
  
})();

} finally {

}
}

break;
}
case "tailstatic_packages_gateway_src_voice_assistant_handoff_test_ts_47_3": {
const fakes = vi.hoisted(() => ({ sockets: [] as any[] }));
await vi.mock(Bun.resolveSync("ws", __jait_original_dir), async () => {
  const { EventEmitter } = await import("node:events");
  class Socket extends EventEmitter {
    static OPEN = 1;
    readyState = 1;
    sent: any[] = [];
    constructor(readonly url?: string) { super(); fakes.sockets.push(this); }
    send(data: string) { this.sent.push(JSON.parse(data)); }
    close() { this.readyState = 3; }
  }
  class Server extends EventEmitter { handleUpgrade() {} }
  return { WebSocket: Socket, WebSocketServer: Server };
});
const { WebSocket } = await import((typeof Bun!=="undefined"?Bun.resolveSync("ws",__jait_original_dir):__jait_require.resolve("ws/package.json").replace(/package\.json$/,"wrapper.mjs")));
const { openDatabase, migrateDatabase } = await import("../../../../packages/gateway/src/db/index.js");
const { messages } = await import("../../../../packages/gateway/src/db/schema.js");
const { SessionService } = await import("../../../../packages/gateway/src/services/sessions.js");
const { UserService } = await import("../../../../packages/gateway/src/services/users.js");
const { loadConfig } = await import("../../../../packages/gateway/src/config.js");
const { VoiceAssistantService } = await import("../../../../packages/gateway/src/voice-assistant/service.js");
const { ToolRegistry } = await import("../../../../packages/gateway/src/tools/registry.js");
const { createHomeAssistantAssistTool } = await import("../../../../packages/gateway/src/tools/homeassistant-tools.js");
/*__jait_scope_open__*/{

try {
await (async()=>{

    fakes.sockets.length = 0;
    const service = new VoiceAssistantService({
      config: { ...loadConfig(), openaiApiKey: "test-key" },
      verifyToken: async () => ({ id: "user", username: "Alice" }),
    });
    const client = new (WebSocket as any)();
    await (service as any).handleConnection(client, { url: "/ws/voice-assistant?token=test", headers: { host: "localhost" } });
    const upstream = fakes.sockets[1];
    upstream.emit("open");
    upstream.emit("message", JSON.stringify({ type: "session.updated" }));
    client.emit("message", JSON.stringify({ type: "initial_text", text: "check my network" }));
    client.emit("message", JSON.stringify({ type: "initial_text", text: "duplicate" }));
    client.emit("message", JSON.stringify({ type: "wake_idle" }));
    const turns = upstream.sent.filter((event: any) => event.type === "conversation.item.create");
    __jait_capture(0, (turns));
    __jait_capture(1, (upstream.sent.filter((event: any) => event.type === "response.create")));
    __jait_capture(2, (client.sent));
  
})();

} finally {

}
}

break;
}
case "tailstatic_packages_gateway_src_voice_assistant_handoff_test_ts_105_3": {
const fakes = vi.hoisted(() => ({ sockets: [] as any[] }));
await vi.mock(Bun.resolveSync("ws", __jait_original_dir), async () => {
  const { EventEmitter } = await import("node:events");
  class Socket extends EventEmitter {
    static OPEN = 1;
    readyState = 1;
    sent: any[] = [];
    constructor(readonly url?: string) { super(); fakes.sockets.push(this); }
    send(data: string) { this.sent.push(JSON.parse(data)); }
    close() { this.readyState = 3; }
  }
  class Server extends EventEmitter { handleUpgrade() {} }
  return { WebSocket: Socket, WebSocketServer: Server };
});
const { WebSocket } = await import((typeof Bun!=="undefined"?Bun.resolveSync("ws",__jait_original_dir):__jait_require.resolve("ws/package.json").replace(/package\.json$/,"wrapper.mjs")));
const { openDatabase, migrateDatabase } = await import("../../../../packages/gateway/src/db/index.js");
const { messages } = await import("../../../../packages/gateway/src/db/schema.js");
const { SessionService } = await import("../../../../packages/gateway/src/services/sessions.js");
const { UserService } = await import("../../../../packages/gateway/src/services/users.js");
const { loadConfig } = await import("../../../../packages/gateway/src/config.js");
const { VoiceAssistantService } = await import("../../../../packages/gateway/src/voice-assistant/service.js");
const { ToolRegistry } = await import("../../../../packages/gateway/src/tools/registry.js");
const { createHomeAssistantAssistTool } = await import("../../../../packages/gateway/src/tools/homeassistant-tools.js");
/*__jait_scope_open__*/{

try {
await (async()=>{

    fakes.sockets.length = 0;
    const { db, sqlite } = await openDatabase(":memory:");
    try {
      migrateDatabase(sqlite);
      const user = new UserService(db).createUser("voice-owner", "password123");
      const sessionService = new SessionService(db);
      const broadcastToUser = vi.fn();
      const service = new VoiceAssistantService({
        config: { ...loadConfig(), openaiApiKey: "test-key" },
        verifyToken: async () => user,
        sessionService,
        ws: { broadcastToUser } as never,
      });
      const client = new (WebSocket as any)();
      await (service as any).handleConnection(client, { url: "/ws/voice-assistant?token=test", headers: { host: "localhost" } });
      const upstream = fakes.sockets[1];
      const emit = (event: object) => upstream.emit("message", JSON.stringify(event));
      emit({ type: "session.updated" });
      __jait_capture(0, (sessionService.list("active", user.id)));
      client.emit("message", JSON.stringify({ type: "initial_text", text: "Start here" }));
      emit({ type: "input_audio_buffer.committed", item_id: "question" });
      emit({ type: "response.output_audio_transcript.delta", item_id: "answer", delta: "Partial" });
      emit({ type: "response.output_audio_transcript.done", item_id: "answer", transcript: "Hello there" });
      emit({ type: "response.audio_transcript.done", item_id: "answer", transcript: "Hello there" });
      emit({ type: "conversation.item.input_audio_transcription.completed", item_id: "question", transcript: "Hello jade" });
      const [chat] = sessionService.list("active", user.id);
      __jait_capture(1, (chat), ({ name: "GPT Live", userId: user.id, projectId: null }));
      __jait_captureType(2, (sessionService.getById(chat.id, "another-user")));
      __jait_capture(3, (db.select().from(messages).orderBy(messages.createdAt).all().map(row => [row.sessionId, row.role, row.content])), ([
        [chat.id, "user", "Start here"],
        [chat.id, "user", "Hello Jait"],
        [chat.id, "assistant", "Hello there"],
      ]));
      __jait_capture(4, (broadcastToUser.mock.calls.map(([owner, event]) => [owner, event.type])), ([
        [user.id, "chat.created"], [user.id, "chat.updated"], [user.id, "chat.updated"],
      ]));
    } finally {
      sqlite.close();
    }
  
})();

} finally {

}
}

break;
}
case "tailstatic_packages_gateway_src_voice_assistant_handoff_test_ts_147_3": {
const fakes = vi.hoisted(() => ({ sockets: [] as any[] }));
await vi.mock(Bun.resolveSync("ws", __jait_original_dir), async () => {
  const { EventEmitter } = await import("node:events");
  class Socket extends EventEmitter {
    static OPEN = 1;
    readyState = 1;
    sent: any[] = [];
    constructor(readonly url?: string) { super(); fakes.sockets.push(this); }
    send(data: string) { this.sent.push(JSON.parse(data)); }
    close() { this.readyState = 3; }
  }
  class Server extends EventEmitter { handleUpgrade() {} }
  return { WebSocket: Socket, WebSocketServer: Server };
});
const { WebSocket } = await import((typeof Bun!=="undefined"?Bun.resolveSync("ws",__jait_original_dir):__jait_require.resolve("ws/package.json").replace(/package\.json$/,"wrapper.mjs")));
const { openDatabase, migrateDatabase } = await import("../../../../packages/gateway/src/db/index.js");
const { messages } = await import("../../../../packages/gateway/src/db/schema.js");
const { SessionService } = await import("../../../../packages/gateway/src/services/sessions.js");
const { UserService } = await import("../../../../packages/gateway/src/services/users.js");
const { loadConfig } = await import("../../../../packages/gateway/src/config.js");
const { VoiceAssistantService } = await import("../../../../packages/gateway/src/voice-assistant/service.js");
const { ToolRegistry } = await import("../../../../packages/gateway/src/tools/registry.js");
const { createHomeAssistantAssistTool } = await import("../../../../packages/gateway/src/tools/homeassistant-tools.js");
/*__jait_scope_open__*/{

try {
await (async()=>{

    fakes.sockets.length = 0;
    const service = new VoiceAssistantService({
      config: loadConfig(),
      verifyToken: async () => ({ id: "u1", username: "Alice" }),
      getUserApiKeys: () => ({
        OPENAI_API_KEY: "test-key",
        OPENAI_REALTIME_MODEL: "gpt-realtime-2.1",
        OPENAI_REALTIME_VOICE: "cedar",
        OPENAI_REALTIME_TURN_DETECTION: "server_vad",
      }),
    });
    const client = new (WebSocket as any)();
    await (service as any).handleConnection(client, { url: "/ws/voice-assistant?token=test", headers: { host: "localhost" } });
    const upstream = fakes.sockets[1];
    const upstreamEvent = (event: object) => upstream.emit("message", JSON.stringify(event));
    const clientEvent = (event: object) => client.emit("message", JSON.stringify(event));
    __jait_capture(0, (new URL(upstream.url).searchParams.get("model")));
    upstream.emit("open");
    __jait_capture(1, (upstream.sent[0].session.audio));
    __jait_capture(2, (client.sent));
    upstreamEvent({ type: "session.updated" });
    __jait_capture(3, (client.sent));

    upstreamEvent({ type: "response.created" });
    upstreamEvent({
      type: "response.output_audio.delta",
      item_id: "item1", content_index: 0, delta: Buffer.alloc(48_000).toString("base64"),
    });
    upstreamEvent({ type: "response.output_audio.done" });
    upstreamEvent({ type: "response.done" });
    upstreamEvent({ type: "input_audio_buffer.speech_started" });
    __jait_capture(4, (client.sent));
    __jait_capture(5, (upstream.sent));
    clientEvent({ type: "audio.truncate", itemId: "item1", contentIndex: 0, audioEndMs: 2000 });
    __jait_capture(6, (upstream.sent));
    clientEvent({ type: "audio.truncate", itemId: "item1", contentIndex: 0, audioEndMs: 250 });
    __jait_capture(7, (upstream.sent.at(-1)));
  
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
