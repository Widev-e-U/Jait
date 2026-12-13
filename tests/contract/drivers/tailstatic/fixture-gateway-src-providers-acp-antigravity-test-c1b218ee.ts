// Translated fixture from packages/gateway/src/providers/acp-antigravity.test.ts; expected literals are in tail_static.rs.
import { spawn } from "node:child_process";
import { chmodSync, existsSync, mkdirSync, mkdtempSync, readdirSync, rmSync, writeFileSync } from "node:fs";
import { createServer } from "node:net";
import { join } from "node:path";
import { AcpProvider, resolveLocalBinaryOnPath } from "../../../../packages/gateway/src/providers/acp-provider.js";
import { vi } from '../tailmock.ts';
import { createRequire as __jait_createRequire } from 'node:module';
import { observe as __jait_observe } from '../tailtransport.ts';
import { mkdir as __jait_mkdir } from 'node:fs/promises';
import { fileURLToPath as __jait_fileURLToPath } from 'node:url';
const __jait_original_url=new URL("../../../../packages/gateway/src/providers/acp-antigravity.test.ts",import.meta.url).href;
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
case "tailstatic_packages_gateway_src_providers_acp_antigravity_test_ts_66_3": {


function createTestRoot(prefix: string): string {
  const root = join(__jait_original_dir, "../../../../.jait/artifacts/disposable");
  mkdirSync(root, { recursive: true });
  return mkdtempSync(join(root, prefix));
}
function createFakeAgyBinary(binDir: string): string {
  const agyPath = join(binDir, "agy");
  writeFileSync(
    agyPath,
    `#!${process.execPath}
import fs from "node:fs";
import path from "node:path";
import readline from "node:readline";

const args = process.argv.slice(2);
if (args.includes("--version")) {
  process.stdout.write("1.5.22\\n");
  process.exit(0);
}
if (args[0] === "acp") {
  const rl = readline.createInterface({ input: process.stdin });
  rl.on("line", (line) => {
    if (!line.trim()) return;
    const req = JSON.parse(line);
    if (req.method === "initialize") {
      process.stdout.write(JSON.stringify({
        jsonrpc: "2.0",
        id: req.id,
        result: {
          protocolVersion: 1,
          agentCapabilities: { auth: { logout: {} } },
          agentInfo: { name: "Antigravity ACP Server", version: "1.5.22" },
          authMethods: [
            { id: "oauth-personal", name: "Log in with Google" },
            { id: "terminal-login", name: "Log in from the terminal", type: "terminal", args: ["--login"] },
          ],
        },
      }) + "\\n");
    } else if (req.method === "logout") {
      const tokenPath = path.join(process.env.HOME || "", ".gemini", "antigravity-cli", "antigravity-oauth-token");
      if (fs.existsSync(tokenPath)) fs.rmSync(tokenPath, { force: true });
      process.stdout.write(JSON.stringify({ jsonrpc: "2.0", id: req.id, result: {} }) + "\\n");
    }
  });
}
`,
    "utf8",
  );
  chmodSync(agyPath, 0o755);
  return agyPath;
}
/*__jait_scope_open__*/{
const __jait_hook_2180 = () => {
    vi.unstubAllEnvs();
  };

try {
await (async()=>{

    const dir = createTestRoot("agy-path-");
    try {
      const homeBin = join(dir, "home", ".local", "bin");
      mkdirSync(homeBin, { recursive: true });
      const agyPath = createFakeAgyBinary(homeBin);

      __jait_capture(0, (resolveLocalBinaryOnPath("agy", { PATH: "", HOME: join(dir, "home") })), (agyPath));
      __jait_capture(1, (resolveLocalBinaryOnPath("agy", { PATH: homeBin, HOME: join(dir, "other") })), (agyPath));
      __jait_captureType(2, (resolveLocalBinaryOnPath("agy", { PATH: "", HOME: join(dir, "missing") })));
    } finally {
      rmSync(dir, { recursive: true, force: true });
    }
  
})();

} finally {
await __jait_hook_2180();
}
}

break;
}
case "tailstatic_packages_gateway_src_providers_acp_antigravity_test_ts_81_3": {


function createTestRoot(prefix: string): string {
  const root = join(__jait_original_dir, "../../../../.jait/artifacts/disposable");
  mkdirSync(root, { recursive: true });
  return mkdtempSync(join(root, prefix));
}
function createFakeAgyBinary(binDir: string): string {
  const agyPath = join(binDir, "agy");
  writeFileSync(
    agyPath,
    `#!${process.execPath}
import fs from "node:fs";
import path from "node:path";
import readline from "node:readline";

const args = process.argv.slice(2);
if (args.includes("--version")) {
  process.stdout.write("1.5.22\\n");
  process.exit(0);
}
if (args[0] === "acp") {
  const rl = readline.createInterface({ input: process.stdin });
  rl.on("line", (line) => {
    if (!line.trim()) return;
    const req = JSON.parse(line);
    if (req.method === "initialize") {
      process.stdout.write(JSON.stringify({
        jsonrpc: "2.0",
        id: req.id,
        result: {
          protocolVersion: 1,
          agentCapabilities: { auth: { logout: {} } },
          agentInfo: { name: "Antigravity ACP Server", version: "1.5.22" },
          authMethods: [
            { id: "oauth-personal", name: "Log in with Google" },
            { id: "terminal-login", name: "Log in from the terminal", type: "terminal", args: ["--login"] },
          ],
        },
      }) + "\\n");
    } else if (req.method === "logout") {
      const tokenPath = path.join(process.env.HOME || "", ".gemini", "antigravity-cli", "antigravity-oauth-token");
      if (fs.existsSync(tokenPath)) fs.rmSync(tokenPath, { force: true });
      process.stdout.write(JSON.stringify({ jsonrpc: "2.0", id: req.id, result: {} }) + "\\n");
    }
  });
}
`,
    "utf8",
  );
  chmodSync(agyPath, 0o755);
  return agyPath;
}
/*__jait_scope_open__*/{
const __jait_hook_2180 = () => {
    vi.unstubAllEnvs();
  };

try {
await (async()=>{

    const dir = createTestRoot("agy-local-");
    const binDir = join(dir, "bin");
    const accountHome = join(dir, "account-home");
    mkdirSync(binDir, { recursive: true });
    mkdirSync(accountHome, { recursive: true });
    createFakeAgyBinary(binDir);

    vi.stubEnv("PATH", binDir);
    vi.stubEnv("HOME", dir);

    const provider = new AcpProvider({
      id: "antigravity-acp-1",
      providerType: "antigravity-acp",
      ownerUserId: "user-1",
      name: "Google Antigravity — Privat",
      description: "Google’s AI coding agent",
      command: process.execPath,
      args: [join(__jait_original_dir, "acp-binary-launcher.ts"), "unused-spec"],
      env: { HOME: accountHome },
      auth: "acp",
      registry: {
        id: "antigravity-acp",
        version: "1.5.2",
        distribution: "binary",
      },
    });

    try {
      __jait_capture(0, (await provider.checkAvailability()));
      const signedOut = await provider.getAuthStatus();
      __jait_capture(1, (signedOut));

      const tokenDir = join(accountHome, ".gemini", "antigravity-cli");
      mkdirSync(tokenDir, { recursive: true });
      const tokenFile = join(tokenDir, "antigravity-oauth-token");
      writeFileSync(tokenFile, "oauth-token-bytes", "utf8");

      provider.resetModels();
      const signedIn = await provider.getAuthStatus();
      __jait_capture(2, (signedIn));

      const logoutResult = await provider.logout();
      __jait_capture(3, (logoutResult.ok));
      __jait_capture(4, (existsSync(tokenFile)));
      __jait_capture(5, (await provider.getAuthStatus()));
    } finally {
      await provider.dispose();
      rmSync(dir, { recursive: true, force: true });
    }
  
})();

} finally {
await __jait_hook_2180();
}
}

break;
}
case "tailstatic_packages_gateway_src_providers_acp_antigravity_test_ts_145_3": {


function createTestRoot(prefix: string): string {
  const root = join(__jait_original_dir, "../../../../.jait/artifacts/disposable");
  mkdirSync(root, { recursive: true });
  return mkdtempSync(join(root, prefix));
}
function createFakeAgyBinary(binDir: string): string {
  const agyPath = join(binDir, "agy");
  writeFileSync(
    agyPath,
    `#!${process.execPath}
import fs from "node:fs";
import path from "node:path";
import readline from "node:readline";

const args = process.argv.slice(2);
if (args.includes("--version")) {
  process.stdout.write("1.5.22\\n");
  process.exit(0);
}
if (args[0] === "acp") {
  const rl = readline.createInterface({ input: process.stdin });
  rl.on("line", (line) => {
    if (!line.trim()) return;
    const req = JSON.parse(line);
    if (req.method === "initialize") {
      process.stdout.write(JSON.stringify({
        jsonrpc: "2.0",
        id: req.id,
        result: {
          protocolVersion: 1,
          agentCapabilities: { auth: { logout: {} } },
          agentInfo: { name: "Antigravity ACP Server", version: "1.5.22" },
          authMethods: [
            { id: "oauth-personal", name: "Log in with Google" },
            { id: "terminal-login", name: "Log in from the terminal", type: "terminal", args: ["--login"] },
          ],
        },
      }) + "\\n");
    } else if (req.method === "logout") {
      const tokenPath = path.join(process.env.HOME || "", ".gemini", "antigravity-cli", "antigravity-oauth-token");
      if (fs.existsSync(tokenPath)) fs.rmSync(tokenPath, { force: true });
      process.stdout.write(JSON.stringify({ jsonrpc: "2.0", id: req.id, result: {} }) + "\\n");
    }
  });
}
`,
    "utf8",
  );
  chmodSync(agyPath, 0o755);
  return agyPath;
}
/*__jait_scope_open__*/{
const __jait_hook_2180 = () => {
    vi.unstubAllEnvs();
  };

try {
await (async()=>{

    const dir = createTestRoot("agy-absent-");
    try {
      vi.stubEnv("PATH", "");
      vi.stubEnv("HOME", dir);

      const launcherPath = join(__jait_original_dir, "acp-binary-launcher.ts");
      const provider = new AcpProvider({
        id: "antigravity-acp-2",
        providerType: "antigravity-acp",
        name: "Google Antigravity",
        description: "Google’s AI coding agent",
        command: process.execPath,
        args: [launcherPath, "unused-spec"],
        auth: "acp",
        registry: {
          id: "antigravity-acp",
          version: "1.5.2",
          distribution: "binary",
        },
      });

      const timeout = (provider as unknown as { probeTimeoutMs(): number }).probeTimeoutMs();
      __jait_capture(0, (timeout));
    } finally {
      rmSync(dir, { recursive: true, force: true });
    }
  
})();

} finally {
await __jait_hook_2180();
}
}

break;
}
case "tailstatic_packages_gateway_src_providers_acp_antigravity_test_ts_174_3": {


function createTestRoot(prefix: string): string {
  const root = join(__jait_original_dir, "../../../../.jait/artifacts/disposable");
  mkdirSync(root, { recursive: true });
  return mkdtempSync(join(root, prefix));
}
function createFakeAgyBinary(binDir: string): string {
  const agyPath = join(binDir, "agy");
  writeFileSync(
    agyPath,
    `#!${process.execPath}
import fs from "node:fs";
import path from "node:path";
import readline from "node:readline";

const args = process.argv.slice(2);
if (args.includes("--version")) {
  process.stdout.write("1.5.22\\n");
  process.exit(0);
}
if (args[0] === "acp") {
  const rl = readline.createInterface({ input: process.stdin });
  rl.on("line", (line) => {
    if (!line.trim()) return;
    const req = JSON.parse(line);
    if (req.method === "initialize") {
      process.stdout.write(JSON.stringify({
        jsonrpc: "2.0",
        id: req.id,
        result: {
          protocolVersion: 1,
          agentCapabilities: { auth: { logout: {} } },
          agentInfo: { name: "Antigravity ACP Server", version: "1.5.22" },
          authMethods: [
            { id: "oauth-personal", name: "Log in with Google" },
            { id: "terminal-login", name: "Log in from the terminal", type: "terminal", args: ["--login"] },
          ],
        },
      }) + "\\n");
    } else if (req.method === "logout") {
      const tokenPath = path.join(process.env.HOME || "", ".gemini", "antigravity-cli", "antigravity-oauth-token");
      if (fs.existsSync(tokenPath)) fs.rmSync(tokenPath, { force: true });
      process.stdout.write(JSON.stringify({ jsonrpc: "2.0", id: req.id, result: {} }) + "\\n");
    }
  });
}
`,
    "utf8",
  );
  chmodSync(agyPath, 0o755);
  return agyPath;
}
/*__jait_scope_open__*/{
const __jait_hook_2180 = () => {
    vi.unstubAllEnvs();
  };

try {
await (async()=>{

    const dir = createTestRoot("agy-launcher-cleanup-");
    const sockets = new Set<import("node:net").Socket>();
    const server = createServer((socket) => {
      sockets.add(socket);
      socket.on("error", () => {});
      socket.on("close", () => sockets.delete(socket));
    });

    await new Promise<void>((resolve) => server.listen(0, "127.0.0.1", resolve));
    const address = server.address();
    if (!address || typeof address === "string") throw new Error("Failed to bind test server");

    const binaryRoot = join(dir, "acp-agents");
    const spec = Buffer.from(JSON.stringify({
      id: "antigravity-acp",
      version: "1.5.2",
      target: "linux-x86_64",
      archive: `https://127.0.0.1:${address.port}/agy.zip`,
      cmd: "./agy_acp_server.par",
      args: [],
      env: {},
    }), "utf8").toString("base64url");

    const versionDir = join(binaryRoot, "antigravity-acp", "1.5.2");
    const launcherPath = join(__jait_original_dir, "acp-binary-launcher.ts");
    const child = spawn("bun", [launcherPath, spec], {
      env: { ...process.env, JAIT_ACP_BINARY_ROOT: binaryRoot },
      stdio: "ignore",
    });

    try {
      const deadline = Date.now() + 10_000;
      let sawLockAndTemp = false;
      while (Date.now() < deadline) {
        if (existsSync(versionDir)) {
          const entries = readdirSync(versionDir);
          if (entries.includes("linux-x86_64.lock") && entries.some((entry) => entry.startsWith(".install-"))) {
            sawLockAndTemp = true;
            break;
          }
        }
        await new Promise((resolve) => setTimeout(resolve, 50));
      }
      __jait_capture(0, (sawLockAndTemp));

      const exited = new Promise<void>((resolve) => child.once("exit", () => resolve()));
      child.kill("SIGTERM");
      await exited;

      const remaining = existsSync(versionDir) ? readdirSync(versionDir) : [];
      __jait_capture(1, (remaining));
    } finally {
      if (child.exitCode === null && child.signalCode === null) child.kill("SIGKILL");
      for (const socket of sockets) socket.destroy();
      await new Promise<void>((resolve) => server.close(() => resolve()));
      rmSync(dir, { recursive: true, force: true });
    }
  
})();

} finally {
await __jait_hook_2180();
}
}

break;
}
default: throw new Error('unknown tailstatic fixture');
 }
 return __jait_observations;
}
