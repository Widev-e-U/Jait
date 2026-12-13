// Translated fixture from packages/gateway/src/services/primary-link-pairing.test.ts; expected literals are in tail_static.rs.
import { once } from "node:events";
import { mkdtemp, readdir, readFile, rm, stat } from "node:fs/promises";
import { tmpdir } from "node:os";
import { join } from "node:path";

import { PrimaryLink } from "../../../../packages/gateway/src/services/primary-link.js";
import { vi } from '../tailmock.ts';
import { createRequire as __jait_createRequire } from 'node:module';
import { observe as __jait_observe } from '../tailtransport.ts';
import { mkdir as __jait_mkdir } from 'node:fs/promises';
import { fileURLToPath as __jait_fileURLToPath } from 'node:url';
const __jait_original_url=new URL("../../../../packages/gateway/src/services/primary-link-pairing.test.ts",import.meta.url).href;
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
case "tailstatic_packages_gateway_src_services_primary_link_pairing_test_ts_98_3": {

const { WebSocket, WebSocketServer } = await import((typeof Bun!=="undefined"?Bun.resolveSync("ws",__jait_original_dir):__jait_require.resolve("ws/package.json").replace(/package\.json$/,"wrapper.mjs")));
const bootstrapToken = "test-account-access-token";
const nodeCredential = `jait-node-${"a".repeat(43)}`;
type Frame = {
  type: string;
  payload: Record<string, unknown>;
};
const links: PrimaryLink[] = [];
const servers: WebSocketServer[] = [];
const stateDirectories: string[] = [];
function send(socket: WebSocket, type: string, payload: Frame["payload"]): void {
  socket.send(JSON.stringify({ type, payload }));
}
async function startPrimary() {
  const server = new WebSocketServer({ host: "127.0.0.1", port: 0 });
  servers.push(server);
  const connections: Array<{
    socket: WebSocket;
    url: string | undefined;
    authorization: string | undefined;
    frames: Frame[];
  }> = [];
  let revoked = false;
  let registrationAllowed = true;

  server.on("connection", (socket, request) => {
    const connection = { socket, url: request.url, authorization: request.headers.authorization, frames: [] as Frame[] };
    connections.push(connection);
    if (revoked) {
      send(socket, "error", { code: "UNAUTHORIZED" });
      socket.close(4001, "Node credential revoked");
      return;
    }

    socket.on("message", (data) => {
      const frame = JSON.parse(data.toString()) as Frame;
      connection.frames.push(frame);
      if (frame.type === "node.hello") {
        send(socket, "fs.roots-request", { requestId: "before-registration" });
        if (connection.authorization === `Bearer ${bootstrapToken}`) {
          send(socket, "node.credential", { nodeId: frame.payload.id, credential: nodeCredential });
        }
      } else if (frame.type === "fs.register-node") {
        send(socket, "node.registration", { id: frame.payload.id, ok: registrationAllowed });
      }
    });
    send(socket, "session.created", { authenticated: true });
  });

  await once(server, "listening");
  const address = server.address();
  if (!address || typeof address === "string") throw new Error("Expected a TCP WebSocket server");
  const state = await mkdtemp(join(__jait_fixture_dir, "jait-primary-pairing-"));
  stateDirectories.push(state);
  vi.stubEnv("JAIT_STATE_DIR", state);

  return {
    connections,
    state,
    revoke: () => { revoked = true; },
    refuseRegistration: () => { registrationAllowed = false; },
    createLink: () => {
      const link = new PrimaryLink({
        primaryGateway: `ws://127.0.0.1:${address.port}/ws`,
        nodeName: "Headless fixture",
        requirePairing: true,
      });
      links.push(link);
      return link;
    },
  };
}
const __jait_hook_628 = async () => {
  for (const link of links.splice(0)) link.stop();
  for (const server of servers.splice(0)) {
    for (const socket of server.clients) socket.terminate();
    await new Promise<void>((resolve) => server.close(() => resolve()));
  }
  vi.unstubAllEnvs();
  for (const directory of stateDirectories.splice(0)) {
    await rm(directory, { recursive: true, force: true });
  }
};
/*__jait_scope_open__*/{

try {
await (async()=>{

    const primary = await startPrimary();
    const link = primary.createLink();
    __jait_capture(0, (link.hasStoredCredential()));
    await link.startPaired(bootstrapToken);

    const first = primary.connections[0]!;
    __jait_capture(1, (first.url));
    __jait_capture(2, (first.authorization), (`Bearer ${bootstrapToken}`));
    __jait_capture(3, (first.frames.slice(0, 2)));
    const nodeId = first.frames[0]!.payload.id;
    __jait_capture(4, (nodeId));
    __jait_capture(5, (first.frames[1]!.payload.id), (nodeId));
    __jait_capture(6, (link.hasStoredCredential()));

    const pairingDirectory = join(primary.state, "node-pairings");
    const [credentialFile] = await readdir(pairingDirectory);
    __jait_captureType(7, (credentialFile));
    const credentialPath = join(pairingDirectory, credentialFile!);
    __jait_capture(8, (JSON.parse(await readFile(credentialPath, "utf8"))), ({ nodeId, credential: nodeCredential }));
    if (process.platform !== "win32") __jait_capture(9, ((await stat(credentialPath)).mode & 0o777));

    send(first.socket, "fs.roots-request", { requestId: "after-registration" });
    await vi.waitFor(() => __jait_capture(10, (first.frames)));
    __jait_capture(11, (first.frames.some((frame) => frame.payload.requestId === "before-registration")));

    first.socket.terminate();
    await vi.waitFor(() => {
      __jait_capture(12, (primary.connections[1]?.frames));
    }, { timeout: 5000 });
    __jait_capture(13, (primary.connections[1]?.authorization), (`Bearer ${nodeCredential}`));

    const disconnected = once(primary.connections[1]!.socket, "close");
    link.stop();
    await disconnected;
    const restarted = primary.createLink();
    __jait_capture(14, (restarted.hasStoredCredential()));
    await restarted.startPaired();
    __jait_capture(15, (primary.connections[2]?.authorization), (`Bearer ${nodeCredential}`));
    __jait_capture(16, (primary.connections[2]?.frames[0]?.payload.id), (nodeId));
  
})();

} finally {
await __jait_hook_628();
}
}

break;
}
case "tailstatic_packages_gateway_src_services_primary_link_pairing_test_ts_153_3": {

const { WebSocket, WebSocketServer } = await import((typeof Bun!=="undefined"?Bun.resolveSync("ws",__jait_original_dir):__jait_require.resolve("ws/package.json").replace(/package\.json$/,"wrapper.mjs")));
const bootstrapToken = "test-account-access-token";
const nodeCredential = `jait-node-${"a".repeat(43)}`;
type Frame = {
  type: string;
  payload: Record<string, unknown>;
};
const links: PrimaryLink[] = [];
const servers: WebSocketServer[] = [];
const stateDirectories: string[] = [];
function send(socket: WebSocket, type: string, payload: Frame["payload"]): void {
  socket.send(JSON.stringify({ type, payload }));
}
async function startPrimary() {
  const server = new WebSocketServer({ host: "127.0.0.1", port: 0 });
  servers.push(server);
  const connections: Array<{
    socket: WebSocket;
    url: string | undefined;
    authorization: string | undefined;
    frames: Frame[];
  }> = [];
  let revoked = false;
  let registrationAllowed = true;

  server.on("connection", (socket, request) => {
    const connection = { socket, url: request.url, authorization: request.headers.authorization, frames: [] as Frame[] };
    connections.push(connection);
    if (revoked) {
      send(socket, "error", { code: "UNAUTHORIZED" });
      socket.close(4001, "Node credential revoked");
      return;
    }

    socket.on("message", (data) => {
      const frame = JSON.parse(data.toString()) as Frame;
      connection.frames.push(frame);
      if (frame.type === "node.hello") {
        send(socket, "fs.roots-request", { requestId: "before-registration" });
        if (connection.authorization === `Bearer ${bootstrapToken}`) {
          send(socket, "node.credential", { nodeId: frame.payload.id, credential: nodeCredential });
        }
      } else if (frame.type === "fs.register-node") {
        send(socket, "node.registration", { id: frame.payload.id, ok: registrationAllowed });
      }
    });
    send(socket, "session.created", { authenticated: true });
  });

  await once(server, "listening");
  const address = server.address();
  if (!address || typeof address === "string") throw new Error("Expected a TCP WebSocket server");
  const state = await mkdtemp(join(__jait_fixture_dir, "jait-primary-pairing-"));
  stateDirectories.push(state);
  vi.stubEnv("JAIT_STATE_DIR", state);

  return {
    connections,
    state,
    revoke: () => { revoked = true; },
    refuseRegistration: () => { registrationAllowed = false; },
    createLink: () => {
      const link = new PrimaryLink({
        primaryGateway: `ws://127.0.0.1:${address.port}/ws`,
        nodeName: "Headless fixture",
        requirePairing: true,
      });
      links.push(link);
      return link;
    },
  };
}
const __jait_hook_628 = async () => {
  for (const link of links.splice(0)) link.stop();
  for (const server of servers.splice(0)) {
    for (const socket of server.clients) socket.terminate();
    await new Promise<void>((resolve) => server.close(() => resolve()));
  }
  vi.unstubAllEnvs();
  for (const directory of stateDirectories.splice(0)) {
    await rm(directory, { recursive: true, force: true });
  }
};
/*__jait_scope_open__*/{

try {
await (async()=>{

    const primary = await startPrimary();
    primary.refuseRegistration();
    const link = primary.createLink();

    await __jait_rejected(0, link.startPaired(bootstrapToken));
    __jait_capture(1, (link.hasStoredCredential()));
  
})();

} finally {
await __jait_hook_628();
}
}

break;
}
case "tailstatic_packages_gateway_src_services_primary_link_pairing_test_ts_162_3": {

const { WebSocket, WebSocketServer } = await import((typeof Bun!=="undefined"?Bun.resolveSync("ws",__jait_original_dir):__jait_require.resolve("ws/package.json").replace(/package\.json$/,"wrapper.mjs")));
const bootstrapToken = "test-account-access-token";
const nodeCredential = `jait-node-${"a".repeat(43)}`;
type Frame = {
  type: string;
  payload: Record<string, unknown>;
};
const links: PrimaryLink[] = [];
const servers: WebSocketServer[] = [];
const stateDirectories: string[] = [];
function send(socket: WebSocket, type: string, payload: Frame["payload"]): void {
  socket.send(JSON.stringify({ type, payload }));
}
async function startPrimary() {
  const server = new WebSocketServer({ host: "127.0.0.1", port: 0 });
  servers.push(server);
  const connections: Array<{
    socket: WebSocket;
    url: string | undefined;
    authorization: string | undefined;
    frames: Frame[];
  }> = [];
  let revoked = false;
  let registrationAllowed = true;

  server.on("connection", (socket, request) => {
    const connection = { socket, url: request.url, authorization: request.headers.authorization, frames: [] as Frame[] };
    connections.push(connection);
    if (revoked) {
      send(socket, "error", { code: "UNAUTHORIZED" });
      socket.close(4001, "Node credential revoked");
      return;
    }

    socket.on("message", (data) => {
      const frame = JSON.parse(data.toString()) as Frame;
      connection.frames.push(frame);
      if (frame.type === "node.hello") {
        send(socket, "fs.roots-request", { requestId: "before-registration" });
        if (connection.authorization === `Bearer ${bootstrapToken}`) {
          send(socket, "node.credential", { nodeId: frame.payload.id, credential: nodeCredential });
        }
      } else if (frame.type === "fs.register-node") {
        send(socket, "node.registration", { id: frame.payload.id, ok: registrationAllowed });
      }
    });
    send(socket, "session.created", { authenticated: true });
  });

  await once(server, "listening");
  const address = server.address();
  if (!address || typeof address === "string") throw new Error("Expected a TCP WebSocket server");
  const state = await mkdtemp(join(__jait_fixture_dir, "jait-primary-pairing-"));
  stateDirectories.push(state);
  vi.stubEnv("JAIT_STATE_DIR", state);

  return {
    connections,
    state,
    revoke: () => { revoked = true; },
    refuseRegistration: () => { registrationAllowed = false; },
    createLink: () => {
      const link = new PrimaryLink({
        primaryGateway: `ws://127.0.0.1:${address.port}/ws`,
        nodeName: "Headless fixture",
        requirePairing: true,
      });
      links.push(link);
      return link;
    },
  };
}
const __jait_hook_628 = async () => {
  for (const link of links.splice(0)) link.stop();
  for (const server of servers.splice(0)) {
    for (const socket of server.clients) socket.terminate();
    await new Promise<void>((resolve) => server.close(() => resolve()));
  }
  vi.unstubAllEnvs();
  for (const directory of stateDirectories.splice(0)) {
    await rm(directory, { recursive: true, force: true });
  }
};
/*__jait_scope_open__*/{

try {
await (async()=>{

    const primary = await startPrimary();
    const link = primary.createLink();
    await link.startPaired(bootstrapToken);
    const disconnected = once(primary.connections[0]!.socket, "close");
    link.stop();
    await disconnected;

    primary.revoke();
    const restarted = primary.createLink();
    await __jait_rejected(0, restarted.startPaired());
    __jait_capture(1, (primary.connections.map((connection) => connection.authorization)), ([
      `Bearer ${bootstrapToken}`,
      `Bearer ${nodeCredential}`,
    ]));
  
})();

} finally {
await __jait_hook_628();
}
}

break;
}
default: throw new Error('unknown tailstatic fixture');
 }
 return __jait_observations;
}
