// Translated fixture from packages/gateway/src/services/user-questions.test.ts; expected literals are in tail_static.rs.
import { UserQuestionService } from "../../../../packages/gateway/src/services/user-questions.js";
import { vi } from '../tailmock.ts';
import { createRequire as __jait_createRequire } from 'node:module';
import { observe as __jait_observe } from '../tailtransport.ts';
import { mkdir as __jait_mkdir } from 'node:fs/promises';
import { fileURLToPath as __jait_fileURLToPath } from 'node:url';
const __jait_original_url=new URL("../../../../packages/gateway/src/services/user-questions.test.ts",import.meta.url).href;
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
case "tailstatic_packages_gateway_src_services_user_questions_test_ts_9_3": {


const __jait_hook_122 = () => {
  vi.useRealTimers();
};
/*__jait_scope_open__*/{

try {
await (async()=>{

    const service = new UserQuestionService();
    const resolvedStatuses: string[] = [];
    const observedRequests: string[] = [];
    const trackedService = new UserQuestionService({
      onRequest: (request) => observedRequests.push(request.title),
      onResolved: (request) => resolvedStatuses.push(request.status),
    });

    const resultPromise = trackedService.ask({
      sessionId: "session-1",
      userId: "user-1",
      requestedBy: "user.ask",
      title: "Deployment target",
      questions: [{
        id: "target",
        header: "Target",
        question: "Where should this deploy?",
        options: [{ label: "staging" }, { label: "production" }],
      }],
    });

    const [request] = trackedService.listPending("session-1", "user-1");
    __jait_capture(0, (request));
    __jait_capture(1, (observedRequests));

    __jait_capture(2, (trackedService.submit(request!.id, {
      answers: {
        target: { selected: ["staging"], freeText: null, skipped: false },
      },
    }, "user-1")));

    await __jait_captureResolved(3, (resultPromise));
    __jait_capture(4, (trackedService.listPending("session-1", "user-1")));
    __jait_capture(5, (resolvedStatuses));
    __jait_capture(6, (service.listPending()));

})();

} finally {
await __jait_hook_122();
}
}

break;
}
case "tailstatic_packages_gateway_src_services_user_questions_test_ts_56_3": {


const __jait_hook_122 = () => {
  vi.useRealTimers();
};
/*__jait_scope_open__*/{

try {
await (async()=>{

    vi.useFakeTimers();
    const service = new UserQuestionService();

    const resultPromise = service.ask({
      sessionId: "session-1",
      userId: "user-1",
      title: "Runtime choice",
      questions: [{ id: "runtime", header: "Runtime", question: "Which runtime?" }],
    });
    const [request] = service.listPending("session-1", "user-1");

    __jait_capture(0, (service.cancel(request!.id, "user-2")));
    // Internal callers without a user id still resolve non-room requests.
    __jait_capture(1, (service.submit(request!.id, { answers: {} })));
    __jait_capture(2, (service.listPending("session-1", "user-1")));
    await __jait_captureResolved(3, (resultPromise));

    const second = service.ask({
      sessionId: "session-1",
      userId: "user-1",
      title: "Second choice",
      questions: [{ id: "runtime", header: "Runtime", question: "Which runtime?" }],
    });
    const [fresh] = service.listPending("session-1", "user-1");
    vi.advanceTimersByTime(24 * 60 * 60 * 1000);
    __jait_capture(4, (vi.getTimerCount()));
    __jait_capture(5, (service.listPending("session-1", "user-1")));
    __jait_captureType(6, (fresh!.expiresAt));
    __jait_capture(7, (service.cancel(fresh!.id, "user-1")));
    await __jait_captureResolved(8, (second));
    __jait_capture(9, (service.listPending("session-1", "user-1")));

})();

} finally {
await __jait_hook_122();
}
}

break;
}
case "tailstatic_packages_gateway_src_services_user_questions_test_ts_89_3": {


const __jait_hook_122 = () => {
  vi.useRealTimers();
};
/*__jait_scope_open__*/{

try {
await (async()=>{

    vi.useFakeTimers();
    const service = new UserQuestionService();
    const promise = service.ask({ sessionId: "session-1", userId: "user-1",
      questions: [{ id: "choice", header: "Choice", question: "Which one?" }] });
    vi.advanceTimersByTime(24 * 60 * 60 * 1000);
    const [request] = service.listPending("session-1", "user-1");
    __jait_captureType(0, (request));
    const answers = { choice: { selected: ["yes"], freeText: null, skipped: false } };
    __jait_capture(1, (service.submit(request!.id, { answers }, "user-1")));
    await __jait_captureResolved(2, (promise), ({ answers }));
    __jait_capture(3, (service.listPending()));

})();

} finally {
await __jait_hook_122();
}
}

break;
}
case "tailstatic_packages_gateway_src_services_user_questions_test_ts_107_3_each0": {


const __jait_hook_122 = () => {
  vi.useRealTimers();
};
/*__jait_scope_open__*/{
/*__jait_scope_open__*/{
const tool = "user.ask";

try {
await (async()=>{

    vi.useFakeTimers();
    const service = new UserQuestionService();
    const wake = vi.fn();
    service.onDetachedResolved = wake;
    const id = service.startResumable({ sessionId: "chat", userId: "owner", requestedBy: tool,
      questions: [{ id: "browser", header: "Browser", question: "Finish in the browser" }] });
    const wait = service.waitForAnswer(id, "chat", "owner");
    await vi.advanceTimersByTimeAsync(60_000);
    __jait_capture(0, (await wait));
    __jait_capture(1, (wake.mock.calls));
    __jait_capture(2, (service.submit(id, { answers: {} }, "other")));
    __jait_capture(3, (wake.mock.calls));
    const result = { answers: { browser: { selected: ["Done"], freeText: null, skipped: false } } };
    __jait_capture(4, (service.submit(id, result, "owner")));
    __jait_capture(5, (wake.mock.calls));
    __jait_capture(6, (wake.mock.calls[0]![0]), ({ id, sessionId: "chat", requestedBy: tool, status: "submitted" }));
    __jait_capture(7, (service.submit(id, result, "owner")));
    __jait_capture(8, (await service.waitForAnswer(id, "other-chat", "owner")));
    __jait_capture(9, (await service.waitForAnswer(id, "chat", "owner")), ({ status: "answered", result }));
    __jait_capture(10, (wake.mock.calls));

})();

} finally {
await __jait_hook_122();
}
}
}

break;
}
case "tailstatic_packages_gateway_src_services_user_questions_test_ts_107_3_each1": {


const __jait_hook_122 = () => {
  vi.useRealTimers();
};
/*__jait_scope_open__*/{
/*__jait_scope_open__*/{
const tool = "browser.handoff";

try {
await (async()=>{

    vi.useFakeTimers();
    const service = new UserQuestionService();
    const wake = vi.fn();
    service.onDetachedResolved = wake;
    const id = service.startResumable({ sessionId: "chat", userId: "owner", requestedBy: tool,
      questions: [{ id: "browser", header: "Browser", question: "Finish in the browser" }] });
    const wait = service.waitForAnswer(id, "chat", "owner");
    await vi.advanceTimersByTimeAsync(60_000);
    __jait_capture(0, (await wait));
    __jait_capture(1, (wake.mock.calls));
    __jait_capture(2, (service.submit(id, { answers: {} }, "other")));
    __jait_capture(3, (wake.mock.calls));
    const result = { answers: { browser: { selected: ["Done"], freeText: null, skipped: false } } };
    __jait_capture(4, (service.submit(id, result, "owner")));
    __jait_capture(5, (wake.mock.calls));
    __jait_capture(6, (wake.mock.calls[0]![0]), ({ id, sessionId: "chat", requestedBy: tool, status: "submitted" }));
    __jait_capture(7, (service.submit(id, result, "owner")));
    __jait_capture(8, (await service.waitForAnswer(id, "other-chat", "owner")));
    __jait_capture(9, (await service.waitForAnswer(id, "chat", "owner")), ({ status: "answered", result }));
    __jait_capture(10, (wake.mock.calls));

})();

} finally {
await __jait_hook_122();
}
}
}

break;
}
case "tailstatic_packages_gateway_src_services_user_questions_test_ts_130_3": {


const __jait_hook_122 = () => {
  vi.useRealTimers();
};
/*__jait_scope_open__*/{

try {
await (async()=>{

    vi.useFakeTimers();
    const service = new UserQuestionService();
    const wake = vi.fn();
    service.onDetachedResolved = wake;
    const id = service.startResumable({ sessionId: "chat", questions: [] });
    const first = service.waitForAnswer(id, "chat");
    await vi.advanceTimersByTimeAsync(60_000);
    await first;
    const attached = service.waitForAnswer(id, "chat");
    service.cancel(id);
    __jait_capture(0, (await attached));
    __jait_capture(1, (wake.mock.calls));

})();

} finally {
await __jait_hook_122();
}
}

break;
}
case "tailstatic_packages_gateway_src_services_user_questions_test_ts_145_3": {


const __jait_hook_122 = () => {
  vi.useRealTimers();
};
/*__jait_scope_open__*/{

try {
await (async()=>{

    const service = new UserQuestionService({ roomOwner: (roomId) => roomId === "room-1" ? "owner-1" : null });
    // #271 core path: asker (member-1) != room owner (owner-1). The old
    // fixture used asker == owner, which hid the isForbidden ordering bug.
    const asked = service.ask({
      sessionId: "session-1", userId: "member-1", roomId: "room-1",
      title: "Room choice",
      questions: [{ id: "choice", header: "Choice", question: "Pick one?" }],
    });
    const [request] = service.listPendingForRoom("room-1");
    __jait_captureType(0, (request?.id));
    __jait_capture(1, (request?.roomId));
    __jait_capture(2, (request?.userId));
    service.setRoomMessageId(request!.id, "msg-1");
    __jait_capture(3, (service.listPendingForRoom("room-1")[0]!.roomMessageId));
    __jait_capture(4, (service.listPendingForRoom("room-other")));
    // The asker is request.userId but NOT the room owner: forbidden.
    __jait_capture(5, (service.submit(request!.id, { answers: {} }, "member-1")));
    __jait_capture(6, (service.cancel(request!.id, "member-1")));
    __jait_capture(7, (service.submit(request!.id, { answers: {} }, "someone-else")));
    // No user id can never be verified as the room owner.
    __jait_capture(8, (service.submit(request!.id, { answers: {} })));
    __jait_capture(9, (service.cancel(request!.id)));
    // Only the room owner may answer, even though owner-1 != request.userId.
    __jait_capture(10, (service.submit(request!.id, { answers: {} }, "owner-1")));
    __jait_capture(11, (service.submit(request!.id, { answers: {} }, "owner-1")));
    await __jait_captureResolved(12, (asked));

    // #271 regression: a team member asks (userId = asker), the room owner
    // answers. The room-owner rule alone decides — the generic userId check
    // must not lock the owner out (403), and the asker must not answer.
    const memberAsked = service.ask({
      sessionId: "session-2", userId: "member-1", roomId: "room-1",
      title: "Member choice",
      questions: [{ id: "choice", header: "Choice", question: "Pick one?" }],
    });
    const [memberRequest] = service.listPendingForRoom("room-1");
    __jait_capture(13, (memberRequest?.userId));
    __jait_capture(14, (service.submit(memberRequest!.id, { answers: {} }, "member-1")));
    __jait_capture(15, (service.cancel(memberRequest!.id, "member-1")));
    __jait_capture(16, (service.submit(memberRequest!.id, { answers: {} }, "someone-else")));
    __jait_capture(17, (service.submit(memberRequest!.id, { answers: {} }, "owner-1")));
    await __jait_captureResolved(18, (memberAsked));

})();

} finally {
await __jait_hook_122();
}
}

break;
}
case "tailstatic_packages_gateway_src_services_user_questions_test_ts_190_3": {


const __jait_hook_122 = () => {
  vi.useRealTimers();
};
/*__jait_scope_open__*/{

try {
await (async()=>{

    const service = new UserQuestionService({ roomOwner: (roomId) => roomId === "room-1" ? "owner-1" : null });
    const asked = service.ask({
      sessionId: "session-2", userId: "member-1", roomId: "room-1",
      title: "Room cancel choice",
      questions: [{ id: "choice", header: "Choice", question: "Pick one?" }],
    });
    const [request] = service.listPendingForRoom("room-1");
    __jait_capture(0, (request?.userId));
    __jait_capture(1, (service.cancel(request!.id, "member-1")));
    __jait_capture(2, (service.cancel(request!.id, "someone-else")));
    __jait_capture(3, (service.cancel(request!.id)));
    __jait_capture(4, (service.listPendingForRoom("room-1")));
    // Owner cancel must succeed (200 at the route), not 403.
    __jait_capture(5, (service.cancel(request!.id, "owner-1")));
    await __jait_captureResolved(6, (asked));
    __jait_capture(7, (service.cancel(request!.id, "owner-1")));
    __jait_capture(8, (service.submit(request!.id, { answers: {} }, "owner-1")));

})();

} finally {
await __jait_hook_122();
}
}

break;
}
case "tailstatic_packages_gateway_src_services_user_questions_test_ts_210_3": {


const __jait_hook_122 = () => {
  vi.useRealTimers();
};
/*__jait_scope_open__*/{

try {
await (async()=>{

    const roomQuestion = { roomId: "room-1", title: "Unresolvable room choice", questions: [{ id: "choice", header: "Choice", question: "Pick one?" }] };

    // (a) No roomOwner resolver configured at all.
    const noResolver = new UserQuestionService();
    void noResolver.ask({ sessionId: "session-3", userId: "member-1", ...roomQuestion });
    const [noResolverRequest] = noResolver.listPendingForRoom("room-1");
    __jait_capture(0, (noResolver.submit(noResolverRequest!.id, { answers: {} }, "member-1")));
    __jait_capture(1, (noResolver.submit(noResolverRequest!.id, { answers: {} }, "owner-1")));
    __jait_capture(2, (noResolver.cancel(noResolverRequest!.id, "owner-1")));
    __jait_capture(3, (noResolver.submit(noResolverRequest!.id, { answers: {} })));
    __jait_capture(4, (noResolver.listPendingForRoom("room-1")));

    // (b) Resolver exists but cannot resolve this room (returns null).
    const nullOwner = new UserQuestionService({ roomOwner: () => null });
    void nullOwner.ask({ sessionId: "session-4", userId: "member-1", ...roomQuestion });
    const [nullOwnerRequest] = nullOwner.listPendingForRoom("room-1");
    __jait_capture(5, (nullOwner.submit(nullOwnerRequest!.id, { answers: {} }, "owner-1")));
    __jait_capture(6, (nullOwner.cancel(nullOwnerRequest!.id, "owner-1")));
    __jait_capture(7, (nullOwner.listPendingForRoom("room-1")));

    // (c) Resolver throws: forbidden while it throws, request stays pending,
    // and the owner can still resolve once the lookup recovers.
    let lookupThrows = true;
    const throwing = new UserQuestionService({
      roomOwner: (roomId) => {
        if (lookupThrows) throw new Error("team service unavailable");
        return roomId === "room-1" ? "owner-1" : null;
      },
    });
    const asked = throwing.ask({ sessionId: "session-5", userId: "member-1", ...roomQuestion });
    const [throwingRequest] = throwing.listPendingForRoom("room-1");
    __jait_capture(8, (throwing.submit(throwingRequest!.id, { answers: {} }, "owner-1")));
    __jait_capture(9, (throwing.cancel(throwingRequest!.id, "owner-1")));
    __jait_capture(10, (throwing.listPendingForRoom("room-1")));
    lookupThrows = false;
    __jait_capture(11, (throwing.submit(throwingRequest!.id, { answers: {} }, "owner-1")));
    await __jait_captureResolved(12, (asked));

})();

} finally {
await __jait_hook_122();
}
}

break;
}
default: throw new Error('unknown tailstatic fixture');
 }
 return __jait_observations;
}
