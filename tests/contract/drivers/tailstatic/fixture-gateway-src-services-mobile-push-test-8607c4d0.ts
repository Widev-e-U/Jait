// Translated fixture from packages/gateway/src/services/mobile-push.test.ts; expected literals are in tail_static.rs.
import { migrateDatabase, openDatabase } from "../../../../packages/gateway/src/db/index.js";
import { attentionRevokeTargets, MobilePushService } from "../../../../packages/gateway/src/services/mobile-push.js";
import { vi } from '../tailmock.ts';
import { createRequire as __jait_createRequire } from 'node:module';
import { observe as __jait_observe } from '../tailtransport.ts';
import { mkdir as __jait_mkdir } from 'node:fs/promises';
import { fileURLToPath as __jait_fileURLToPath } from 'node:url';
const __jait_original_url=new URL("../../../../packages/gateway/src/services/mobile-push.test.ts",import.meta.url).href;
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
case "tailstatic_packages_gateway_src_services_mobile_push_test_ts_11_3": {


const registrations = [
  { deviceId: "phone", userId: "user-a", token: "token-phone" },
  { deviceId: "watch", userId: "user-a", token: "token-watch" },
];
/*__jait_scope_open__*/{

try {
await (async()=>{

    __jait_capture(0, (attentionRevokeTargets(registrations, "watch")), ([registrations[0]]));
  
})();

} finally {

}
}

break;
}
case "tailstatic_packages_gateway_src_services_mobile_push_test_ts_15_3": {


const registrations = [
  { deviceId: "phone", userId: "user-a", token: "token-phone" },
  { deviceId: "watch", userId: "user-a", token: "token-watch" },
];
/*__jait_scope_open__*/{

try {
await (async()=>{

    __jait_capture(0, (attentionRevokeTargets(registrations, null)), (registrations));
    __jait_capture(1, (attentionRevokeTargets(registrations, "desktop-desktop")), (registrations));
  
})();

} finally {

}
}

break;
}
case "tailstatic_packages_gateway_src_services_mobile_push_test_ts_20_3": {


const registrations = [
  { deviceId: "phone", userId: "user-a", token: "token-phone" },
  { deviceId: "watch", userId: "user-a", token: "token-watch" },
];
/*__jait_scope_open__*/{

try {
await (async()=>{

    const { db, sqlite } = await openDatabase(":memory:");
    migrateDatabase(sqlite);
    try {
      const send = vi.fn(async (_url: unknown, _init?: RequestInit) => new Response("{}", { status: 200 }));
      const service = new MobilePushService(db, {
        project_id: "test", client_email: "test@example.com", private_key: "unused",
      }, send as typeof fetch);
      Object.assign(service, { accessToken: { value: "test-token", expiresAt: Date.now() + 3600_000 } });
      service.register("phone-a", "user-a", "token-a");
      service.register("phone-b", "user-b", "token-b");
      await service.sendChatCompleted("user-a", { id: "chat-complete:s:1", title: "Chat finished", body: "Done", replaceId: "chat-complete:s", sessionId: "s", link: "/chat?sessionId=s&projectId=p" });
      __jait_capture(0, (send.mock.calls));
      __jait_capture(1, (JSON.parse(send.mock.calls[0]![1]!.body as string)));
    } finally { sqlite.close(); }
  
})();

} finally {

}
}

break;
}
case "tailstatic_packages_gateway_src_services_mobile_push_test_ts_41_3": {


const registrations = [
  { deviceId: "phone", userId: "user-a", token: "token-phone" },
  { deviceId: "watch", userId: "user-a", token: "token-watch" },
];
/*__jait_scope_open__*/{

try {
await (async()=>{

    const { db, sqlite } = await openDatabase(":memory:");
    migrateDatabase(sqlite);
    try {
      const send = vi.fn(async (_url: unknown, _init?: RequestInit) => new Response("{}", { status: 200 }));
      const service = new MobilePushService(db, { project_id: "test", client_email: "test@example.com", private_key: "unused" }, send as typeof fetch);
      Object.assign(service, { accessToken: { value: "test-token", expiresAt: Date.now() + 3600_000 } });
      service.register("phone", "user-a", "token-a");
      await service.sendMessengerMessage("user-a", { roomId: "!room:test", eventId: "$photo", title: "Family", body: "Bob: Photo", timestamp: 1234, image: true, groupSender: "Bob", groupSenderId: "@bob:test" });
      const data = JSON.parse(send.mock.calls[0]![1]!.body as string).message.data;
      __jait_capture(0, (data));
      __jait_capture(1, (JSON.stringify(data)));
      __jait_capture(2, (JSON.stringify(data)));
    } finally { sqlite.close(); }
  
})();

} finally {

}
}

break;
}
case "tailstatic_packages_gateway_src_services_mobile_push_test_ts_57_3": {


const registrations = [
  { deviceId: "phone", userId: "user-a", token: "token-phone" },
  { deviceId: "watch", userId: "user-a", token: "token-watch" },
];
/*__jait_scope_open__*/{

try {
await (async()=>{

    const { db, sqlite } = await openDatabase(":memory:");
    migrateDatabase(sqlite);
    const warn = vi.spyOn(console, "warn").mockImplementation(() => {});
    try {
      const send = vi.fn(async (_url: unknown, init?: RequestInit) => {
        const token = JSON.parse(init!.body as string).message.token;
        return new Response("{}", { status: token === "bad-token" ? 503 : 200 });
      });
      const service = new MobilePushService(db, {
        project_id: "test", client_email: "test@example.com", private_key: "unused",
      }, send as typeof fetch);
      Object.assign(service, { accessToken: { value: "test-token", expiresAt: Date.now() + 3600_000 } });
      service.register("stale", "user-a", "bad-token");
      service.register("phone-a", "user-a", "token-a");
      service.register("phone-b", "user-b", "token-b");
      await service.sendChatNotificationRead("user-a", {
        id: "completion-1", sessionId: "s", replaceId: "chat-complete:s", read: true,
      });
      const messages = send.mock.calls.map((call) => JSON.parse(call[1]!.body as string).message);
      __jait_capture(0, (messages));
      __jait_capture(1, (messages.map((message) => message.token).sort()));
      __jait_capture(2, (messages.find((message) => message.token === "token-a")));
      __jait_capture(3, (warn.mock.calls));
    } finally { warn.mockRestore(); sqlite.close(); }
  
})();

} finally {

}
}

break;
}
case "tailstatic_packages_gateway_src_services_mobile_push_test_ts_86_3": {


const registrations = [
  { deviceId: "phone", userId: "user-a", token: "token-phone" },
  { deviceId: "watch", userId: "user-a", token: "token-watch" },
];
/*__jait_scope_open__*/{

try {
await (async()=>{

    const { db, sqlite } = await openDatabase(":memory:");
    migrateDatabase(sqlite);
    try {
      const send = vi.fn(async (_url: unknown, _init?: RequestInit) => new Response("{}", { status: 200 }));
      const service = new MobilePushService(db, {
        project_id: "test", client_email: "test@example.com", private_key: "unused",
      }, send as typeof fetch);
      Object.assign(service, { accessToken: { value: "test-token", expiresAt: Date.now() + 3600_000 } });
      service.register("phone", "user-a", "token-phone");
      await service.sendAttention({ key: "question:q1", kind: "question", requestId: "q1", sessionId: "s1",
        userId: "user-a", title: "Question", body: "Choose", urgent: false, actions: [], link: "/",
        createdAt: new Date().toISOString(), expiresAt: null });
      const body = JSON.parse(send.mock.calls[0]![1]!.body as string);
      __jait_capture(0, (body.message.android));
      __jait_captureType(1, (JSON.parse(body.message.data.item).expiresAt));
    } finally { sqlite.close(); }
  
})();

} finally {

}
}

break;
}
case "tailstatic_packages_gateway_src_services_mobile_push_test_ts_105_3": {


const registrations = [
  { deviceId: "phone", userId: "user-a", token: "token-phone" },
  { deviceId: "watch", userId: "user-a", token: "token-watch" },
];
/*__jait_scope_open__*/{

try {
await (async()=>{

    const { db, sqlite } = await openDatabase(":memory:");
    migrateDatabase(sqlite);
    try {
      const send = vi.fn(async (_url: unknown, _init?: RequestInit) => new Response("{}", { status: 200 }));
      const service = new MobilePushService(db, {
        project_id: "test", client_email: "test@example.com", private_key: "unused",
      }, send as typeof fetch);
      Object.assign(service, { accessToken: { value: "test-token", expiresAt: Date.now() + 3600_000 } });
      service.register("phone-a", "user-a", "token-a");

      await service.sendChatCompleted("user-a", {
        id: "chat-complete:s:1", title: "Lady Merge-a-Lot · Chat finished", body: "Junior Software Engineer · Done",
        replaceId: "chat-complete:s", sessionId: "s", link: "/chat?sessionId=s&projectId=p",
        agentId: "01a1117a-495f-7dde-a504-7643383195f8", agentName: "Lady Merge-a-Lot",
        agentRole: "Junior Software Engineer", agentAvatar: "Orbit",
      });
      // FCM data values are strings only, so identity must survive as flat strings.
      __jait_capture(0, (JSON.parse(send.mock.calls[0]![1]!.body as string).message.data));

      await service.sendChatCompleted("user-a", {
        id: "chat-complete:s:2", title: "Chat finished", body: "Done", sessionId: "s",
      });
      const absent = JSON.parse(send.mock.calls[1]![1]!.body as string).message.data;
      __jait_capture(1, (Object.keys(absent).filter((key) => key.startsWith("agent"))));
    } finally { sqlite.close(); }
  
})();

} finally {

}
}

break;
}
case "tailstatic_packages_gateway_src_services_mobile_push_test_ts_139_3": {


const registrations = [
  { deviceId: "phone", userId: "user-a", token: "token-phone" },
  { deviceId: "watch", userId: "user-a", token: "token-watch" },
];
/*__jait_scope_open__*/{

try {
await (async()=>{

    const { db, sqlite } = await openDatabase(":memory:");
    migrateDatabase(sqlite);
    new MobilePushService(db, null).register("android-primary", "user-a", "token-a");
    __jait_capture(0, (new MobilePushService(db, null).list("user-a")));
    sqlite.close();
  
})();

} finally {

}
}

break;
}
case "tailstatic_packages_gateway_src_services_mobile_push_test_ts_149_3": {


const registrations = [
  { deviceId: "phone", userId: "user-a", token: "token-phone" },
  { deviceId: "watch", userId: "user-a", token: "token-watch" },
];
/*__jait_scope_open__*/{

try {
await (async()=>{

    const { db, sqlite } = await openDatabase(":memory:");
    migrateDatabase(sqlite);
    const service = new MobilePushService(db, null);
    service.register("android-primary", "user-a", "old-token");
    service.register("android-primary", "user-a", "new-token");
    service.register("android-secondary", "user-b", "other-token");
    __jait_capture(0, (service.list("user-a")));
    __jait_capture(1, (service.unregister("android-primary", "user-b")));
    __jait_capture(2, (service.unregister("android-primary", "user-a")));
    __jait_capture(3, (service.list("user-a")));
    __jait_capture(4, (service.list("user-b")));
    sqlite.close();
  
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
