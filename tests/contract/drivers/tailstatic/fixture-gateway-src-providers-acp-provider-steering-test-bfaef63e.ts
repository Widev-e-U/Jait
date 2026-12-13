// Translated fixture from packages/gateway/src/providers/acp-provider-steering.test.ts; expected literals are in tail_static.rs.
import { AcpProvider } from "../../../../packages/gateway/src/providers/acp-provider.js";
import { createRequire as __jait_createRequire } from 'node:module';
import { observe as __jait_observe } from '../tailtransport.ts';
import { mkdir as __jait_mkdir } from 'node:fs/promises';
import { fileURLToPath as __jait_fileURLToPath } from 'node:url';
const __jait_original_url=new URL("../../../../packages/gateway/src/providers/acp-provider-steering.test.ts",import.meta.url).href;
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
case "tailstatic_packages_gateway_src_providers_acp_provider_steering_test_ts_37_3_each0": {


function agentScript(supported: boolean, outcome: string, expectImage = false): string {
  return `
    const readline = require("node:readline");
    const send = (id, result) => process.stdout.write(JSON.stringify({ jsonrpc: "2.0", id, result }) + "\\n");
    let pending;
    readline.createInterface({ input: process.stdin }).on("line", line => {
      const request = JSON.parse(line);
      if (request.method === "initialize") {
        send(request.id, { protocolVersion: 1, agentCapabilities: {}, authMethods: [], _meta: { steering: { supported: ${supported} } } });
      } else if (request.method === "session/new") {
        send(request.id, { sessionId: "fake-session" });
      } else if (request.method === "session/prompt") {
        pending = request.id;
        process.stdout.write(JSON.stringify({ jsonrpc: "2.0", method: "session/update", params: { sessionId: "fake-session", update: { sessionUpdate: "agent_message_chunk", content: { type: "text", text: "ready" } } } }) + "\\n");
      } else if (request.method === "_session/steering") {
        const valid = request.params.sessionId === "fake-session"
          && request.params.prompt[0].text === "steer message"
          && request.params._meta.steering.idleBehavior === "promptRequired"
          && (${expectImage} ? request.params.prompt.length === 2
            && request.params.prompt[1].type === "image"
            && request.params.prompt[1].mimeType === "image/png"
            && request.params.prompt[1].data === "AAAA" : request.params.prompt.length === 1);
        send(request.id, { outcome: valid ? ${JSON.stringify(outcome)} : "invalid-payload" });
        send(pending, { stopReason: "end_turn" });
      } else if (request.method === "session/cancel") {
        if (pending !== undefined) send(pending, { stopReason: "cancelled" });
      } else { send(request.id, {}); }
    });
  `;
}
/*__jait_scope_open__*/{
/*__jait_scope_open__*/{
const outcome = "injected";

try {
await (async()=>{

    const provider = new AcpProvider({ id: "codex", name: "Codex", description: "Test", command: process.execPath, args: ["-e", agentScript(true, outcome)] });
    try {
      const session = await provider.startSession({ threadId: "steering-test", workingDirectory: process.cwd() });
      __jait_capture(0, (await provider.steerTurn(session.id, "steer message")));
      let ready!: () => void;
      const started = new Promise<void>(resolve => { ready = resolve; });
      const unsubscribe = provider.onEvent(event => { if (event.type === "token") ready(); });
      const turn = provider.sendTurn(session.id, "original message");
      try {
        await started;
        const steering = provider.steerTurn(session.id, "steer message");
        if (outcome === "unknown") await __jait_rejected(1, steering);
        else __jait_capture(2, (await steering), (outcome !== "promptRequired"));
        await turn;
        __jait_capture(3, (await provider.steerTurn(session.id, "steer message")));
      } finally { unsubscribe(); }
    } finally { await provider.dispose(); }
  
})();

} finally {

}
}
}

break;
}
case "tailstatic_packages_gateway_src_providers_acp_provider_steering_test_ts_37_3_each1": {


function agentScript(supported: boolean, outcome: string, expectImage = false): string {
  return `
    const readline = require("node:readline");
    const send = (id, result) => process.stdout.write(JSON.stringify({ jsonrpc: "2.0", id, result }) + "\\n");
    let pending;
    readline.createInterface({ input: process.stdin }).on("line", line => {
      const request = JSON.parse(line);
      if (request.method === "initialize") {
        send(request.id, { protocolVersion: 1, agentCapabilities: {}, authMethods: [], _meta: { steering: { supported: ${supported} } } });
      } else if (request.method === "session/new") {
        send(request.id, { sessionId: "fake-session" });
      } else if (request.method === "session/prompt") {
        pending = request.id;
        process.stdout.write(JSON.stringify({ jsonrpc: "2.0", method: "session/update", params: { sessionId: "fake-session", update: { sessionUpdate: "agent_message_chunk", content: { type: "text", text: "ready" } } } }) + "\\n");
      } else if (request.method === "_session/steering") {
        const valid = request.params.sessionId === "fake-session"
          && request.params.prompt[0].text === "steer message"
          && request.params._meta.steering.idleBehavior === "promptRequired"
          && (${expectImage} ? request.params.prompt.length === 2
            && request.params.prompt[1].type === "image"
            && request.params.prompt[1].mimeType === "image/png"
            && request.params.prompt[1].data === "AAAA" : request.params.prompt.length === 1);
        send(request.id, { outcome: valid ? ${JSON.stringify(outcome)} : "invalid-payload" });
        send(pending, { stopReason: "end_turn" });
      } else if (request.method === "session/cancel") {
        if (pending !== undefined) send(pending, { stopReason: "cancelled" });
      } else { send(request.id, {}); }
    });
  `;
}
/*__jait_scope_open__*/{
/*__jait_scope_open__*/{
const outcome = "startedNewTurn";

try {
await (async()=>{

    const provider = new AcpProvider({ id: "codex", name: "Codex", description: "Test", command: process.execPath, args: ["-e", agentScript(true, outcome)] });
    try {
      const session = await provider.startSession({ threadId: "steering-test", workingDirectory: process.cwd() });
      __jait_capture(0, (await provider.steerTurn(session.id, "steer message")));
      let ready!: () => void;
      const started = new Promise<void>(resolve => { ready = resolve; });
      const unsubscribe = provider.onEvent(event => { if (event.type === "token") ready(); });
      const turn = provider.sendTurn(session.id, "original message");
      try {
        await started;
        const steering = provider.steerTurn(session.id, "steer message");
        if (outcome === "unknown") await __jait_rejected(1, steering);
        else __jait_capture(2, (await steering), (outcome !== "promptRequired"));
        await turn;
        __jait_capture(3, (await provider.steerTurn(session.id, "steer message")));
      } finally { unsubscribe(); }
    } finally { await provider.dispose(); }
  
})();

} finally {

}
}
}

break;
}
case "tailstatic_packages_gateway_src_providers_acp_provider_steering_test_ts_37_3_each2": {


function agentScript(supported: boolean, outcome: string, expectImage = false): string {
  return `
    const readline = require("node:readline");
    const send = (id, result) => process.stdout.write(JSON.stringify({ jsonrpc: "2.0", id, result }) + "\\n");
    let pending;
    readline.createInterface({ input: process.stdin }).on("line", line => {
      const request = JSON.parse(line);
      if (request.method === "initialize") {
        send(request.id, { protocolVersion: 1, agentCapabilities: {}, authMethods: [], _meta: { steering: { supported: ${supported} } } });
      } else if (request.method === "session/new") {
        send(request.id, { sessionId: "fake-session" });
      } else if (request.method === "session/prompt") {
        pending = request.id;
        process.stdout.write(JSON.stringify({ jsonrpc: "2.0", method: "session/update", params: { sessionId: "fake-session", update: { sessionUpdate: "agent_message_chunk", content: { type: "text", text: "ready" } } } }) + "\\n");
      } else if (request.method === "_session/steering") {
        const valid = request.params.sessionId === "fake-session"
          && request.params.prompt[0].text === "steer message"
          && request.params._meta.steering.idleBehavior === "promptRequired"
          && (${expectImage} ? request.params.prompt.length === 2
            && request.params.prompt[1].type === "image"
            && request.params.prompt[1].mimeType === "image/png"
            && request.params.prompt[1].data === "AAAA" : request.params.prompt.length === 1);
        send(request.id, { outcome: valid ? ${JSON.stringify(outcome)} : "invalid-payload" });
        send(pending, { stopReason: "end_turn" });
      } else if (request.method === "session/cancel") {
        if (pending !== undefined) send(pending, { stopReason: "cancelled" });
      } else { send(request.id, {}); }
    });
  `;
}
/*__jait_scope_open__*/{
/*__jait_scope_open__*/{
const outcome = "promptRequired";

try {
await (async()=>{

    const provider = new AcpProvider({ id: "codex", name: "Codex", description: "Test", command: process.execPath, args: ["-e", agentScript(true, outcome)] });
    try {
      const session = await provider.startSession({ threadId: "steering-test", workingDirectory: process.cwd() });
      __jait_capture(0, (await provider.steerTurn(session.id, "steer message")));
      let ready!: () => void;
      const started = new Promise<void>(resolve => { ready = resolve; });
      const unsubscribe = provider.onEvent(event => { if (event.type === "token") ready(); });
      const turn = provider.sendTurn(session.id, "original message");
      try {
        await started;
        const steering = provider.steerTurn(session.id, "steer message");
        if (outcome === "unknown") await __jait_rejected(1, steering);
        else __jait_capture(2, (await steering), (outcome !== "promptRequired"));
        await turn;
        __jait_capture(3, (await provider.steerTurn(session.id, "steer message")));
      } finally { unsubscribe(); }
    } finally { await provider.dispose(); }
  
})();

} finally {

}
}
}

break;
}
case "tailstatic_packages_gateway_src_providers_acp_provider_steering_test_ts_37_3_each3": {


function agentScript(supported: boolean, outcome: string, expectImage = false): string {
  return `
    const readline = require("node:readline");
    const send = (id, result) => process.stdout.write(JSON.stringify({ jsonrpc: "2.0", id, result }) + "\\n");
    let pending;
    readline.createInterface({ input: process.stdin }).on("line", line => {
      const request = JSON.parse(line);
      if (request.method === "initialize") {
        send(request.id, { protocolVersion: 1, agentCapabilities: {}, authMethods: [], _meta: { steering: { supported: ${supported} } } });
      } else if (request.method === "session/new") {
        send(request.id, { sessionId: "fake-session" });
      } else if (request.method === "session/prompt") {
        pending = request.id;
        process.stdout.write(JSON.stringify({ jsonrpc: "2.0", method: "session/update", params: { sessionId: "fake-session", update: { sessionUpdate: "agent_message_chunk", content: { type: "text", text: "ready" } } } }) + "\\n");
      } else if (request.method === "_session/steering") {
        const valid = request.params.sessionId === "fake-session"
          && request.params.prompt[0].text === "steer message"
          && request.params._meta.steering.idleBehavior === "promptRequired"
          && (${expectImage} ? request.params.prompt.length === 2
            && request.params.prompt[1].type === "image"
            && request.params.prompt[1].mimeType === "image/png"
            && request.params.prompt[1].data === "AAAA" : request.params.prompt.length === 1);
        send(request.id, { outcome: valid ? ${JSON.stringify(outcome)} : "invalid-payload" });
        send(pending, { stopReason: "end_turn" });
      } else if (request.method === "session/cancel") {
        if (pending !== undefined) send(pending, { stopReason: "cancelled" });
      } else { send(request.id, {}); }
    });
  `;
}
/*__jait_scope_open__*/{
/*__jait_scope_open__*/{
const outcome = "unknown";

try {
await (async()=>{

    const provider = new AcpProvider({ id: "codex", name: "Codex", description: "Test", command: process.execPath, args: ["-e", agentScript(true, outcome)] });
    try {
      const session = await provider.startSession({ threadId: "steering-test", workingDirectory: process.cwd() });
      __jait_capture(0, (await provider.steerTurn(session.id, "steer message")));
      let ready!: () => void;
      const started = new Promise<void>(resolve => { ready = resolve; });
      const unsubscribe = provider.onEvent(event => { if (event.type === "token") ready(); });
      const turn = provider.sendTurn(session.id, "original message");
      try {
        await started;
        const steering = provider.steerTurn(session.id, "steer message");
        if (outcome === "unknown") await __jait_rejected(1, steering);
        else __jait_capture(2, (await steering), (outcome !== "promptRequired"));
        await turn;
        __jait_capture(3, (await provider.steerTurn(session.id, "steer message")));
      } finally { unsubscribe(); }
    } finally { await provider.dispose(); }
  
})();

} finally {

}
}
}

break;
}
case "tailstatic_packages_gateway_src_providers_acp_provider_steering_test_ts_57_3": {


function agentScript(supported: boolean, outcome: string, expectImage = false): string {
  return `
    const readline = require("node:readline");
    const send = (id, result) => process.stdout.write(JSON.stringify({ jsonrpc: "2.0", id, result }) + "\\n");
    let pending;
    readline.createInterface({ input: process.stdin }).on("line", line => {
      const request = JSON.parse(line);
      if (request.method === "initialize") {
        send(request.id, { protocolVersion: 1, agentCapabilities: {}, authMethods: [], _meta: { steering: { supported: ${supported} } } });
      } else if (request.method === "session/new") {
        send(request.id, { sessionId: "fake-session" });
      } else if (request.method === "session/prompt") {
        pending = request.id;
        process.stdout.write(JSON.stringify({ jsonrpc: "2.0", method: "session/update", params: { sessionId: "fake-session", update: { sessionUpdate: "agent_message_chunk", content: { type: "text", text: "ready" } } } }) + "\\n");
      } else if (request.method === "_session/steering") {
        const valid = request.params.sessionId === "fake-session"
          && request.params.prompt[0].text === "steer message"
          && request.params._meta.steering.idleBehavior === "promptRequired"
          && (${expectImage} ? request.params.prompt.length === 2
            && request.params.prompt[1].type === "image"
            && request.params.prompt[1].mimeType === "image/png"
            && request.params.prompt[1].data === "AAAA" : request.params.prompt.length === 1);
        send(request.id, { outcome: valid ? ${JSON.stringify(outcome)} : "invalid-payload" });
        send(pending, { stopReason: "end_turn" });
      } else if (request.method === "session/cancel") {
        if (pending !== undefined) send(pending, { stopReason: "cancelled" });
      } else { send(request.id, {}); }
    });
  `;
}
/*__jait_scope_open__*/{

try {
await (async()=>{

    const provider = new AcpProvider({ id: "codex", name: "Codex", description: "Test", command: process.execPath, args: ["-e", agentScript(true, "injected", true)] });
    try {
      const session = await provider.startSession({ threadId: "steering-image", workingDirectory: process.cwd() });
      let ready!: () => void;
      const started = new Promise<void>(resolve => { ready = resolve; });
      const unsubscribe = provider.onEvent(event => { if (event.type === "token") ready(); });
      const turn = provider.sendTurn(session.id, "original message");
      try {
        await started;
        const accepted = await provider.steerTurn(session.id, "steer message", undefined, [
          { name: "shot.png", mimeType: "image/png", data: "AAAA" },
          "/tmp/ignored-path.png",
        ]);
        __jait_capture(0, (accepted));
        await turn;
      } finally { unsubscribe(); }
    } finally { await provider.dispose(); }
  
})();

} finally {

}
}

break;
}
case "tailstatic_packages_gateway_src_providers_acp_provider_steering_test_ts_77_3": {


function agentScript(supported: boolean, outcome: string, expectImage = false): string {
  return `
    const readline = require("node:readline");
    const send = (id, result) => process.stdout.write(JSON.stringify({ jsonrpc: "2.0", id, result }) + "\\n");
    let pending;
    readline.createInterface({ input: process.stdin }).on("line", line => {
      const request = JSON.parse(line);
      if (request.method === "initialize") {
        send(request.id, { protocolVersion: 1, agentCapabilities: {}, authMethods: [], _meta: { steering: { supported: ${supported} } } });
      } else if (request.method === "session/new") {
        send(request.id, { sessionId: "fake-session" });
      } else if (request.method === "session/prompt") {
        pending = request.id;
        process.stdout.write(JSON.stringify({ jsonrpc: "2.0", method: "session/update", params: { sessionId: "fake-session", update: { sessionUpdate: "agent_message_chunk", content: { type: "text", text: "ready" } } } }) + "\\n");
      } else if (request.method === "_session/steering") {
        const valid = request.params.sessionId === "fake-session"
          && request.params.prompt[0].text === "steer message"
          && request.params._meta.steering.idleBehavior === "promptRequired"
          && (${expectImage} ? request.params.prompt.length === 2
            && request.params.prompt[1].type === "image"
            && request.params.prompt[1].mimeType === "image/png"
            && request.params.prompt[1].data === "AAAA" : request.params.prompt.length === 1);
        send(request.id, { outcome: valid ? ${JSON.stringify(outcome)} : "invalid-payload" });
        send(pending, { stopReason: "end_turn" });
      } else if (request.method === "session/cancel") {
        if (pending !== undefined) send(pending, { stopReason: "cancelled" });
      } else { send(request.id, {}); }
    });
  `;
}
/*__jait_scope_open__*/{

try {
await (async()=>{

    const provider = new AcpProvider({ id: "custom", name: "Custom", description: "Test", command: process.execPath, args: ["-e", agentScript(false, "unknown")] });
    try {
      const session = await provider.startSession({ threadId: "unsupported-steering", workingDirectory: process.cwd() });
      const ready = new Promise<void>(resolve => {
        provider.onEvent(event => { if (event.type === "token") resolve(); });
      });
      const turn = provider.sendTurn(session.id, "original message");
      await ready;
      __jait_capture(0, (await provider.steerTurn(session.id, "steer message")));
      await provider.interruptTurn(session.id);
      await turn;
    } finally { await provider.dispose(); }
  
})();

} finally {

}
}

break;
}
case "tailstatic_packages_gateway_src_providers_acp_provider_steering_test_ts_92_3_each0": {


function agentScript(supported: boolean, outcome: string, expectImage = false): string {
  return `
    const readline = require("node:readline");
    const send = (id, result) => process.stdout.write(JSON.stringify({ jsonrpc: "2.0", id, result }) + "\\n");
    let pending;
    readline.createInterface({ input: process.stdin }).on("line", line => {
      const request = JSON.parse(line);
      if (request.method === "initialize") {
        send(request.id, { protocolVersion: 1, agentCapabilities: {}, authMethods: [], _meta: { steering: { supported: ${supported} } } });
      } else if (request.method === "session/new") {
        send(request.id, { sessionId: "fake-session" });
      } else if (request.method === "session/prompt") {
        pending = request.id;
        process.stdout.write(JSON.stringify({ jsonrpc: "2.0", method: "session/update", params: { sessionId: "fake-session", update: { sessionUpdate: "agent_message_chunk", content: { type: "text", text: "ready" } } } }) + "\\n");
      } else if (request.method === "_session/steering") {
        const valid = request.params.sessionId === "fake-session"
          && request.params.prompt[0].text === "steer message"
          && request.params._meta.steering.idleBehavior === "promptRequired"
          && (${expectImage} ? request.params.prompt.length === 2
            && request.params.prompt[1].type === "image"
            && request.params.prompt[1].mimeType === "image/png"
            && request.params.prompt[1].data === "AAAA" : request.params.prompt.length === 1);
        send(request.id, { outcome: valid ? ${JSON.stringify(outcome)} : "invalid-payload" });
        send(pending, { stopReason: "end_turn" });
      } else if (request.method === "session/cancel") {
        if (pending !== undefined) send(pending, { stopReason: "cancelled" });
      } else { send(request.id, {}); }
    });
  `;
}
/*__jait_scope_open__*/{
/*__jait_scope_open__*/{
const { id, agentName, extension, concurrentPromptSteering } = { id: "codex", agentName: "codex-acp", extension: true };

try {
await (async()=>{

    const steeringMethod = extension ? "_session/steering" : "session/prompt";
    const steeringResult = extension ? { outcome: "injected" } : { stopReason: "end_turn" };
    const script = `
      const readline = require("node:readline");
      const write = (value) => console.log(JSON.stringify({ jsonrpc: "2.0", ...value }));
      const send = (id, result) => write({ id, result });
      const token = (text) => write({ method: "session/update", params: {
        sessionId: "fake-session", update: { sessionUpdate: "agent_message_chunk", content: { type: "text", text } },
      } });
      let original;
      let steer;
      readline.createInterface({ input: process.stdin }).on("line", line => {
        const request = JSON.parse(line);
        if (request.method === "initialize") {
          send(request.id, ${JSON.stringify({
            protocolVersion: 1,
            agentInfo: { name: agentName, version: "1.0.0" },
            ...(extension ? { _meta: { steering: { supported: true } } } : {}),
          })});
        } else if (request.method === "session/new") {
          send(request.id, { sessionId: "fake-session" });
        } else if (request.method === "session/prompt" && request.params.prompt[0].text === "original message") {
          original = request.id;
          token("ready");
        } else if (request.method === ${JSON.stringify(steeringMethod)} && original !== undefined && steer === undefined
          && request.params.sessionId === "fake-session" && request.params.prompt[0].text === "steer message"
          && request.params.prompt[1]?.type === "image" && request.params.prompt[1].data === "AAAA") {
          steer = request.id;
          send(original, { stopReason: "end_turn" });
          write({ id: "permission", method: "session/request_permission", params: {
            sessionId: "fake-session", toolCall: { toolCallId: "checkpoint", title: "Wait before responding" },
            options: [{ optionId: "allow", name: "Allow", kind: "allow_once" }],
          } });
        } else if (request.id === "permission" && request.result?.outcome?.optionId === "allow") {
          token("steered output");
          send(steer, ${JSON.stringify(steeringResult)});
        } else { send(request.id, {}); }
      });
    `;
    const provider = new AcpProvider({
      id,
      name: agentName,
      description: "Test",
      command: process.execPath,
      args: ["-e", script],
      concurrentPromptSteering,
    });
    try {
      const session = await provider.startSession({ threadId: "concurrent-steering", workingDirectory: process.cwd() });
      __jait_capture(0, (await provider.steerTurn(session.id, "steer message")));
      let ready!: () => void;
      let approve!: (requestId: string) => void;
      const started = new Promise<void>(resolve => { ready = resolve; });
      const approval = new Promise<string>(resolve => { approve = resolve; });
      const events: string[] = [];
      provider.onEvent(event => {
        if (event.type === "token") {
          events.push(event.content);
          if (event.content === "ready") ready();
        } else if (event.type === "tool.approval-required") {
          approve(event.requestId);
        } else if (event.type === "turn.completed") {
          events.push(event.type);
        }
      });
      const turn = provider.sendTurn(session.id, "original message");
      await started;
      const steered = provider.steerTurn(session.id, "steer message", undefined, [
        { name: "shot.png", mimeType: "image/png", data: "AAAA" },
      ]);
      const requestId = await approval;
      await new Promise<void>(resolve => setImmediate(resolve));
      __jait_capture(1, (events));
      __jait_capture(2, (await provider.steerTurn(session.id, "extra message")));
      await provider.respondToApproval(session.id, requestId, true);
      __jait_capture(3, (await steered));
      await turn;
      __jait_capture(4, (events));
      __jait_capture(5, (await provider.steerTurn(session.id, "steer message")));
    } finally { await provider.dispose(); }
  
})();

} finally {

}
}
}

break;
}
case "tailstatic_packages_gateway_src_providers_acp_provider_steering_test_ts_92_3_each1": {


function agentScript(supported: boolean, outcome: string, expectImage = false): string {
  return `
    const readline = require("node:readline");
    const send = (id, result) => process.stdout.write(JSON.stringify({ jsonrpc: "2.0", id, result }) + "\\n");
    let pending;
    readline.createInterface({ input: process.stdin }).on("line", line => {
      const request = JSON.parse(line);
      if (request.method === "initialize") {
        send(request.id, { protocolVersion: 1, agentCapabilities: {}, authMethods: [], _meta: { steering: { supported: ${supported} } } });
      } else if (request.method === "session/new") {
        send(request.id, { sessionId: "fake-session" });
      } else if (request.method === "session/prompt") {
        pending = request.id;
        process.stdout.write(JSON.stringify({ jsonrpc: "2.0", method: "session/update", params: { sessionId: "fake-session", update: { sessionUpdate: "agent_message_chunk", content: { type: "text", text: "ready" } } } }) + "\\n");
      } else if (request.method === "_session/steering") {
        const valid = request.params.sessionId === "fake-session"
          && request.params.prompt[0].text === "steer message"
          && request.params._meta.steering.idleBehavior === "promptRequired"
          && (${expectImage} ? request.params.prompt.length === 2
            && request.params.prompt[1].type === "image"
            && request.params.prompt[1].mimeType === "image/png"
            && request.params.prompt[1].data === "AAAA" : request.params.prompt.length === 1);
        send(request.id, { outcome: valid ? ${JSON.stringify(outcome)} : "invalid-payload" });
        send(pending, { stopReason: "end_turn" });
      } else if (request.method === "session/cancel") {
        if (pending !== undefined) send(pending, { stopReason: "cancelled" });
      } else { send(request.id, {}); }
    });
  `;
}
/*__jait_scope_open__*/{
/*__jait_scope_open__*/{
const { id, agentName, extension, concurrentPromptSteering } = { id: "claude-code", agentName: "claude-agent-acp", extension: true };

try {
await (async()=>{

    const steeringMethod = extension ? "_session/steering" : "session/prompt";
    const steeringResult = extension ? { outcome: "injected" } : { stopReason: "end_turn" };
    const script = `
      const readline = require("node:readline");
      const write = (value) => console.log(JSON.stringify({ jsonrpc: "2.0", ...value }));
      const send = (id, result) => write({ id, result });
      const token = (text) => write({ method: "session/update", params: {
        sessionId: "fake-session", update: { sessionUpdate: "agent_message_chunk", content: { type: "text", text } },
      } });
      let original;
      let steer;
      readline.createInterface({ input: process.stdin }).on("line", line => {
        const request = JSON.parse(line);
        if (request.method === "initialize") {
          send(request.id, ${JSON.stringify({
            protocolVersion: 1,
            agentInfo: { name: agentName, version: "1.0.0" },
            ...(extension ? { _meta: { steering: { supported: true } } } : {}),
          })});
        } else if (request.method === "session/new") {
          send(request.id, { sessionId: "fake-session" });
        } else if (request.method === "session/prompt" && request.params.prompt[0].text === "original message") {
          original = request.id;
          token("ready");
        } else if (request.method === ${JSON.stringify(steeringMethod)} && original !== undefined && steer === undefined
          && request.params.sessionId === "fake-session" && request.params.prompt[0].text === "steer message"
          && request.params.prompt[1]?.type === "image" && request.params.prompt[1].data === "AAAA") {
          steer = request.id;
          send(original, { stopReason: "end_turn" });
          write({ id: "permission", method: "session/request_permission", params: {
            sessionId: "fake-session", toolCall: { toolCallId: "checkpoint", title: "Wait before responding" },
            options: [{ optionId: "allow", name: "Allow", kind: "allow_once" }],
          } });
        } else if (request.id === "permission" && request.result?.outcome?.optionId === "allow") {
          token("steered output");
          send(steer, ${JSON.stringify(steeringResult)});
        } else { send(request.id, {}); }
      });
    `;
    const provider = new AcpProvider({
      id,
      name: agentName,
      description: "Test",
      command: process.execPath,
      args: ["-e", script],
      concurrentPromptSteering,
    });
    try {
      const session = await provider.startSession({ threadId: "concurrent-steering", workingDirectory: process.cwd() });
      __jait_capture(0, (await provider.steerTurn(session.id, "steer message")));
      let ready!: () => void;
      let approve!: (requestId: string) => void;
      const started = new Promise<void>(resolve => { ready = resolve; });
      const approval = new Promise<string>(resolve => { approve = resolve; });
      const events: string[] = [];
      provider.onEvent(event => {
        if (event.type === "token") {
          events.push(event.content);
          if (event.content === "ready") ready();
        } else if (event.type === "tool.approval-required") {
          approve(event.requestId);
        } else if (event.type === "turn.completed") {
          events.push(event.type);
        }
      });
      const turn = provider.sendTurn(session.id, "original message");
      await started;
      const steered = provider.steerTurn(session.id, "steer message", undefined, [
        { name: "shot.png", mimeType: "image/png", data: "AAAA" },
      ]);
      const requestId = await approval;
      await new Promise<void>(resolve => setImmediate(resolve));
      __jait_capture(1, (events));
      __jait_capture(2, (await provider.steerTurn(session.id, "extra message")));
      await provider.respondToApproval(session.id, requestId, true);
      __jait_capture(3, (await steered));
      await turn;
      __jait_capture(4, (events));
      __jait_capture(5, (await provider.steerTurn(session.id, "steer message")));
    } finally { await provider.dispose(); }
  
})();

} finally {

}
}
}

break;
}
case "tailstatic_packages_gateway_src_providers_acp_provider_steering_test_ts_92_3_each2": {


function agentScript(supported: boolean, outcome: string, expectImage = false): string {
  return `
    const readline = require("node:readline");
    const send = (id, result) => process.stdout.write(JSON.stringify({ jsonrpc: "2.0", id, result }) + "\\n");
    let pending;
    readline.createInterface({ input: process.stdin }).on("line", line => {
      const request = JSON.parse(line);
      if (request.method === "initialize") {
        send(request.id, { protocolVersion: 1, agentCapabilities: {}, authMethods: [], _meta: { steering: { supported: ${supported} } } });
      } else if (request.method === "session/new") {
        send(request.id, { sessionId: "fake-session" });
      } else if (request.method === "session/prompt") {
        pending = request.id;
        process.stdout.write(JSON.stringify({ jsonrpc: "2.0", method: "session/update", params: { sessionId: "fake-session", update: { sessionUpdate: "agent_message_chunk", content: { type: "text", text: "ready" } } } }) + "\\n");
      } else if (request.method === "_session/steering") {
        const valid = request.params.sessionId === "fake-session"
          && request.params.prompt[0].text === "steer message"
          && request.params._meta.steering.idleBehavior === "promptRequired"
          && (${expectImage} ? request.params.prompt.length === 2
            && request.params.prompt[1].type === "image"
            && request.params.prompt[1].mimeType === "image/png"
            && request.params.prompt[1].data === "AAAA" : request.params.prompt.length === 1);
        send(request.id, { outcome: valid ? ${JSON.stringify(outcome)} : "invalid-payload" });
        send(pending, { stopReason: "end_turn" });
      } else if (request.method === "session/cancel") {
        if (pending !== undefined) send(pending, { stopReason: "cancelled" });
      } else { send(request.id, {}); }
    });
  `;
}
/*__jait_scope_open__*/{
/*__jait_scope_open__*/{
const { id, agentName, extension, concurrentPromptSteering } = { id: "custom-extension", agentName: "Custom agent", extension: true, concurrentPromptSteering: true };

try {
await (async()=>{

    const steeringMethod = extension ? "_session/steering" : "session/prompt";
    const steeringResult = extension ? { outcome: "injected" } : { stopReason: "end_turn" };
    const script = `
      const readline = require("node:readline");
      const write = (value) => console.log(JSON.stringify({ jsonrpc: "2.0", ...value }));
      const send = (id, result) => write({ id, result });
      const token = (text) => write({ method: "session/update", params: {
        sessionId: "fake-session", update: { sessionUpdate: "agent_message_chunk", content: { type: "text", text } },
      } });
      let original;
      let steer;
      readline.createInterface({ input: process.stdin }).on("line", line => {
        const request = JSON.parse(line);
        if (request.method === "initialize") {
          send(request.id, ${JSON.stringify({
            protocolVersion: 1,
            agentInfo: { name: agentName, version: "1.0.0" },
            ...(extension ? { _meta: { steering: { supported: true } } } : {}),
          })});
        } else if (request.method === "session/new") {
          send(request.id, { sessionId: "fake-session" });
        } else if (request.method === "session/prompt" && request.params.prompt[0].text === "original message") {
          original = request.id;
          token("ready");
        } else if (request.method === ${JSON.stringify(steeringMethod)} && original !== undefined && steer === undefined
          && request.params.sessionId === "fake-session" && request.params.prompt[0].text === "steer message"
          && request.params.prompt[1]?.type === "image" && request.params.prompt[1].data === "AAAA") {
          steer = request.id;
          send(original, { stopReason: "end_turn" });
          write({ id: "permission", method: "session/request_permission", params: {
            sessionId: "fake-session", toolCall: { toolCallId: "checkpoint", title: "Wait before responding" },
            options: [{ optionId: "allow", name: "Allow", kind: "allow_once" }],
          } });
        } else if (request.id === "permission" && request.result?.outcome?.optionId === "allow") {
          token("steered output");
          send(steer, ${JSON.stringify(steeringResult)});
        } else { send(request.id, {}); }
      });
    `;
    const provider = new AcpProvider({
      id,
      name: agentName,
      description: "Test",
      command: process.execPath,
      args: ["-e", script],
      concurrentPromptSteering,
    });
    try {
      const session = await provider.startSession({ threadId: "concurrent-steering", workingDirectory: process.cwd() });
      __jait_capture(0, (await provider.steerTurn(session.id, "steer message")));
      let ready!: () => void;
      let approve!: (requestId: string) => void;
      const started = new Promise<void>(resolve => { ready = resolve; });
      const approval = new Promise<string>(resolve => { approve = resolve; });
      const events: string[] = [];
      provider.onEvent(event => {
        if (event.type === "token") {
          events.push(event.content);
          if (event.content === "ready") ready();
        } else if (event.type === "tool.approval-required") {
          approve(event.requestId);
        } else if (event.type === "turn.completed") {
          events.push(event.type);
        }
      });
      const turn = provider.sendTurn(session.id, "original message");
      await started;
      const steered = provider.steerTurn(session.id, "steer message", undefined, [
        { name: "shot.png", mimeType: "image/png", data: "AAAA" },
      ]);
      const requestId = await approval;
      await new Promise<void>(resolve => setImmediate(resolve));
      __jait_capture(1, (events));
      __jait_capture(2, (await provider.steerTurn(session.id, "extra message")));
      await provider.respondToApproval(session.id, requestId, true);
      __jait_capture(3, (await steered));
      await turn;
      __jait_capture(4, (events));
      __jait_capture(5, (await provider.steerTurn(session.id, "steer message")));
    } finally { await provider.dispose(); }
  
})();

} finally {

}
}
}

break;
}
case "tailstatic_packages_gateway_src_providers_acp_provider_steering_test_ts_92_3_each3": {


function agentScript(supported: boolean, outcome: string, expectImage = false): string {
  return `
    const readline = require("node:readline");
    const send = (id, result) => process.stdout.write(JSON.stringify({ jsonrpc: "2.0", id, result }) + "\\n");
    let pending;
    readline.createInterface({ input: process.stdin }).on("line", line => {
      const request = JSON.parse(line);
      if (request.method === "initialize") {
        send(request.id, { protocolVersion: 1, agentCapabilities: {}, authMethods: [], _meta: { steering: { supported: ${supported} } } });
      } else if (request.method === "session/new") {
        send(request.id, { sessionId: "fake-session" });
      } else if (request.method === "session/prompt") {
        pending = request.id;
        process.stdout.write(JSON.stringify({ jsonrpc: "2.0", method: "session/update", params: { sessionId: "fake-session", update: { sessionUpdate: "agent_message_chunk", content: { type: "text", text: "ready" } } } }) + "\\n");
      } else if (request.method === "_session/steering") {
        const valid = request.params.sessionId === "fake-session"
          && request.params.prompt[0].text === "steer message"
          && request.params._meta.steering.idleBehavior === "promptRequired"
          && (${expectImage} ? request.params.prompt.length === 2
            && request.params.prompt[1].type === "image"
            && request.params.prompt[1].mimeType === "image/png"
            && request.params.prompt[1].data === "AAAA" : request.params.prompt.length === 1);
        send(request.id, { outcome: valid ? ${JSON.stringify(outcome)} : "invalid-payload" });
        send(pending, { stopReason: "end_turn" });
      } else if (request.method === "session/cancel") {
        if (pending !== undefined) send(pending, { stopReason: "cancelled" });
      } else { send(request.id, {}); }
    });
  `;
}
/*__jait_scope_open__*/{
/*__jait_scope_open__*/{
const { id, agentName, extension, concurrentPromptSteering } = { id: "custom-concurrent", agentName: "Custom agent", extension: false, concurrentPromptSteering: true };

try {
await (async()=>{

    const steeringMethod = extension ? "_session/steering" : "session/prompt";
    const steeringResult = extension ? { outcome: "injected" } : { stopReason: "end_turn" };
    const script = `
      const readline = require("node:readline");
      const write = (value) => console.log(JSON.stringify({ jsonrpc: "2.0", ...value }));
      const send = (id, result) => write({ id, result });
      const token = (text) => write({ method: "session/update", params: {
        sessionId: "fake-session", update: { sessionUpdate: "agent_message_chunk", content: { type: "text", text } },
      } });
      let original;
      let steer;
      readline.createInterface({ input: process.stdin }).on("line", line => {
        const request = JSON.parse(line);
        if (request.method === "initialize") {
          send(request.id, ${JSON.stringify({
            protocolVersion: 1,
            agentInfo: { name: agentName, version: "1.0.0" },
            ...(extension ? { _meta: { steering: { supported: true } } } : {}),
          })});
        } else if (request.method === "session/new") {
          send(request.id, { sessionId: "fake-session" });
        } else if (request.method === "session/prompt" && request.params.prompt[0].text === "original message") {
          original = request.id;
          token("ready");
        } else if (request.method === ${JSON.stringify(steeringMethod)} && original !== undefined && steer === undefined
          && request.params.sessionId === "fake-session" && request.params.prompt[0].text === "steer message"
          && request.params.prompt[1]?.type === "image" && request.params.prompt[1].data === "AAAA") {
          steer = request.id;
          send(original, { stopReason: "end_turn" });
          write({ id: "permission", method: "session/request_permission", params: {
            sessionId: "fake-session", toolCall: { toolCallId: "checkpoint", title: "Wait before responding" },
            options: [{ optionId: "allow", name: "Allow", kind: "allow_once" }],
          } });
        } else if (request.id === "permission" && request.result?.outcome?.optionId === "allow") {
          token("steered output");
          send(steer, ${JSON.stringify(steeringResult)});
        } else { send(request.id, {}); }
      });
    `;
    const provider = new AcpProvider({
      id,
      name: agentName,
      description: "Test",
      command: process.execPath,
      args: ["-e", script],
      concurrentPromptSteering,
    });
    try {
      const session = await provider.startSession({ threadId: "concurrent-steering", workingDirectory: process.cwd() });
      __jait_capture(0, (await provider.steerTurn(session.id, "steer message")));
      let ready!: () => void;
      let approve!: (requestId: string) => void;
      const started = new Promise<void>(resolve => { ready = resolve; });
      const approval = new Promise<string>(resolve => { approve = resolve; });
      const events: string[] = [];
      provider.onEvent(event => {
        if (event.type === "token") {
          events.push(event.content);
          if (event.content === "ready") ready();
        } else if (event.type === "tool.approval-required") {
          approve(event.requestId);
        } else if (event.type === "turn.completed") {
          events.push(event.type);
        }
      });
      const turn = provider.sendTurn(session.id, "original message");
      await started;
      const steered = provider.steerTurn(session.id, "steer message", undefined, [
        { name: "shot.png", mimeType: "image/png", data: "AAAA" },
      ]);
      const requestId = await approval;
      await new Promise<void>(resolve => setImmediate(resolve));
      __jait_capture(1, (events));
      __jait_capture(2, (await provider.steerTurn(session.id, "extra message")));
      await provider.respondToApproval(session.id, requestId, true);
      __jait_capture(3, (await steered));
      await turn;
      __jait_capture(4, (events));
      __jait_capture(5, (await provider.steerTurn(session.id, "steer message")));
    } finally { await provider.dispose(); }
  
})();

} finally {

}
}
}

break;
}
case "tailstatic_packages_gateway_src_providers_acp_provider_steering_test_ts_92_3_each4": {


function agentScript(supported: boolean, outcome: string, expectImage = false): string {
  return `
    const readline = require("node:readline");
    const send = (id, result) => process.stdout.write(JSON.stringify({ jsonrpc: "2.0", id, result }) + "\\n");
    let pending;
    readline.createInterface({ input: process.stdin }).on("line", line => {
      const request = JSON.parse(line);
      if (request.method === "initialize") {
        send(request.id, { protocolVersion: 1, agentCapabilities: {}, authMethods: [], _meta: { steering: { supported: ${supported} } } });
      } else if (request.method === "session/new") {
        send(request.id, { sessionId: "fake-session" });
      } else if (request.method === "session/prompt") {
        pending = request.id;
        process.stdout.write(JSON.stringify({ jsonrpc: "2.0", method: "session/update", params: { sessionId: "fake-session", update: { sessionUpdate: "agent_message_chunk", content: { type: "text", text: "ready" } } } }) + "\\n");
      } else if (request.method === "_session/steering") {
        const valid = request.params.sessionId === "fake-session"
          && request.params.prompt[0].text === "steer message"
          && request.params._meta.steering.idleBehavior === "promptRequired"
          && (${expectImage} ? request.params.prompt.length === 2
            && request.params.prompt[1].type === "image"
            && request.params.prompt[1].mimeType === "image/png"
            && request.params.prompt[1].data === "AAAA" : request.params.prompt.length === 1);
        send(request.id, { outcome: valid ? ${JSON.stringify(outcome)} : "invalid-payload" });
        send(pending, { stopReason: "end_turn" });
      } else if (request.method === "session/cancel") {
        if (pending !== undefined) send(pending, { stopReason: "cancelled" });
      } else { send(request.id, {}); }
    });
  `;
}
/*__jait_scope_open__*/{
/*__jait_scope_open__*/{
const { id, agentName, extension, concurrentPromptSteering } = { id: "custom-agy-account", agentName: "Antigravity ACP Server", extension: false };

try {
await (async()=>{

    const steeringMethod = extension ? "_session/steering" : "session/prompt";
    const steeringResult = extension ? { outcome: "injected" } : { stopReason: "end_turn" };
    const script = `
      const readline = require("node:readline");
      const write = (value) => console.log(JSON.stringify({ jsonrpc: "2.0", ...value }));
      const send = (id, result) => write({ id, result });
      const token = (text) => write({ method: "session/update", params: {
        sessionId: "fake-session", update: { sessionUpdate: "agent_message_chunk", content: { type: "text", text } },
      } });
      let original;
      let steer;
      readline.createInterface({ input: process.stdin }).on("line", line => {
        const request = JSON.parse(line);
        if (request.method === "initialize") {
          send(request.id, ${JSON.stringify({
            protocolVersion: 1,
            agentInfo: { name: agentName, version: "1.0.0" },
            ...(extension ? { _meta: { steering: { supported: true } } } : {}),
          })});
        } else if (request.method === "session/new") {
          send(request.id, { sessionId: "fake-session" });
        } else if (request.method === "session/prompt" && request.params.prompt[0].text === "original message") {
          original = request.id;
          token("ready");
        } else if (request.method === ${JSON.stringify(steeringMethod)} && original !== undefined && steer === undefined
          && request.params.sessionId === "fake-session" && request.params.prompt[0].text === "steer message"
          && request.params.prompt[1]?.type === "image" && request.params.prompt[1].data === "AAAA") {
          steer = request.id;
          send(original, { stopReason: "end_turn" });
          write({ id: "permission", method: "session/request_permission", params: {
            sessionId: "fake-session", toolCall: { toolCallId: "checkpoint", title: "Wait before responding" },
            options: [{ optionId: "allow", name: "Allow", kind: "allow_once" }],
          } });
        } else if (request.id === "permission" && request.result?.outcome?.optionId === "allow") {
          token("steered output");
          send(steer, ${JSON.stringify(steeringResult)});
        } else { send(request.id, {}); }
      });
    `;
    const provider = new AcpProvider({
      id,
      name: agentName,
      description: "Test",
      command: process.execPath,
      args: ["-e", script],
      concurrentPromptSteering,
    });
    try {
      const session = await provider.startSession({ threadId: "concurrent-steering", workingDirectory: process.cwd() });
      __jait_capture(0, (await provider.steerTurn(session.id, "steer message")));
      let ready!: () => void;
      let approve!: (requestId: string) => void;
      const started = new Promise<void>(resolve => { ready = resolve; });
      const approval = new Promise<string>(resolve => { approve = resolve; });
      const events: string[] = [];
      provider.onEvent(event => {
        if (event.type === "token") {
          events.push(event.content);
          if (event.content === "ready") ready();
        } else if (event.type === "tool.approval-required") {
          approve(event.requestId);
        } else if (event.type === "turn.completed") {
          events.push(event.type);
        }
      });
      const turn = provider.sendTurn(session.id, "original message");
      await started;
      const steered = provider.steerTurn(session.id, "steer message", undefined, [
        { name: "shot.png", mimeType: "image/png", data: "AAAA" },
      ]);
      const requestId = await approval;
      await new Promise<void>(resolve => setImmediate(resolve));
      __jait_capture(1, (events));
      __jait_capture(2, (await provider.steerTurn(session.id, "extra message")));
      await provider.respondToApproval(session.id, requestId, true);
      __jait_capture(3, (await steered));
      await turn;
      __jait_capture(4, (events));
      __jait_capture(5, (await provider.steerTurn(session.id, "steer message")));
    } finally { await provider.dispose(); }
  
})();

} finally {

}
}
}

break;
}
case "tailstatic_packages_gateway_src_providers_acp_provider_steering_test_ts_183_3": {


function agentScript(supported: boolean, outcome: string, expectImage = false): string {
  return `
    const readline = require("node:readline");
    const send = (id, result) => process.stdout.write(JSON.stringify({ jsonrpc: "2.0", id, result }) + "\\n");
    let pending;
    readline.createInterface({ input: process.stdin }).on("line", line => {
      const request = JSON.parse(line);
      if (request.method === "initialize") {
        send(request.id, { protocolVersion: 1, agentCapabilities: {}, authMethods: [], _meta: { steering: { supported: ${supported} } } });
      } else if (request.method === "session/new") {
        send(request.id, { sessionId: "fake-session" });
      } else if (request.method === "session/prompt") {
        pending = request.id;
        process.stdout.write(JSON.stringify({ jsonrpc: "2.0", method: "session/update", params: { sessionId: "fake-session", update: { sessionUpdate: "agent_message_chunk", content: { type: "text", text: "ready" } } } }) + "\\n");
      } else if (request.method === "_session/steering") {
        const valid = request.params.sessionId === "fake-session"
          && request.params.prompt[0].text === "steer message"
          && request.params._meta.steering.idleBehavior === "promptRequired"
          && (${expectImage} ? request.params.prompt.length === 2
            && request.params.prompt[1].type === "image"
            && request.params.prompt[1].mimeType === "image/png"
            && request.params.prompt[1].data === "AAAA" : request.params.prompt.length === 1);
        send(request.id, { outcome: valid ? ${JSON.stringify(outcome)} : "invalid-payload" });
        send(pending, { stopReason: "end_turn" });
      } else if (request.method === "session/cancel") {
        if (pending !== undefined) send(pending, { stopReason: "cancelled" });
      } else { send(request.id, {}); }
    });
  `;
}
/*__jait_scope_open__*/{

try {
await (async()=>{

    const expected = [
      { name: "local", command: "fixture-command", args: ["--fixture"], env: [{ name: "FIXTURE", value: "value" }] },
      { type: "http", name: "http", url: "https://http.invalid/mcp", headers: [{ name: "X-Fixture", value: "http" }] },
      { type: "sse", name: "sse", url: "https://sse.invalid/events", headers: [{ name: "X-Fixture", value: "sse" }] },
    ];
    const script = `
      const readline = require("node:readline");
      const expected = ${JSON.stringify(expected)};
      readline.createInterface({ input: process.stdin }).on("line", line => {
        const request = JSON.parse(line);
        let result = {};
        if (request.method === "initialize") result = { protocolVersion: 1, agentCapabilities: {}, authMethods: [] };
        if (request.method === "session/new") {
          if (JSON.stringify(request.params.mcpServers) !== JSON.stringify(expected)) {
            process.stdout.write(JSON.stringify({ jsonrpc: "2.0", id: request.id, error: { code: -32602, message: "MCP configuration was changed" } }) + "\\n");
            return;
          }
          result = { sessionId: "mcp-fixture" };
        }
        process.stdout.write(JSON.stringify({ jsonrpc: "2.0", id: request.id, result }) + "\\n");
      });
    `;
    const provider = new AcpProvider({ id: "codex", name: "Codex", description: "Test", command: process.execPath, args: ["-e", script] });
    try {
      const session = await provider.startSession({ threadId: "mcp-test", workingDirectory: process.cwd(), mode: "default", mcpServers: [
        { name: "local", transport: "stdio", command: "fixture-command", args: ["--fixture"], env: { FIXTURE: "value" } },
        { name: "http", transport: "http", url: "https://http.invalid/mcp", headers: { "X-Fixture": "http" } },
        { name: "sse", transport: "sse", url: "https://sse.invalid/events", headers: { "X-Fixture": "sse" } },
      ] });
      __jait_capture(0, (session.status));
    } finally { await provider.dispose(); }
  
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
