// Translated fixture from packages/gateway/src/services/loop-checks.test.ts; expected literals are in tail_static.rs.
import { execFileSync, spawnSync } from "node:child_process";
import { mkdtemp, mkdir, rm, writeFile } from "node:fs/promises";
import { join, resolve } from "node:path";
import { openDatabase, migrateDatabase } from "../../../../packages/gateway/src/db/index.js";
import { SessionService } from "../../../../packages/gateway/src/services/sessions.js";
import { ChatLoopService, chatLoopInstructions } from "../../../../packages/gateway/src/services/chat-loops.js";
import * as systemOne from "../../../../packages/gateway/src/services/system-one.js";
import { captureGuard, isProtectedPath, memoryGuardStore, publicLoopView, terminalCheckRunner, type LoopCheckRunner } from "../../../../packages/gateway/src/services/loop-checks.js";
import { createLoopTools } from "../../../../packages/gateway/src/tools/loop-tools.js";
import { vi } from '../tailmock.ts';
import { createRequire as __jait_createRequire } from 'node:module';
import { observe as __jait_observe } from '../tailtransport.ts';
import { mkdir as __jait_mkdir } from 'node:fs/promises';
import { fileURLToPath as __jait_fileURLToPath } from 'node:url';
const __jait_original_url=new URL("../../../../packages/gateway/src/services/loop-checks.test.ts",import.meta.url).href;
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
case "tailstatic_packages_gateway_src_services_loop_checks_test_ts_77_3": {


const processRunner: LoopCheckRunner = async ({ check, cwd }) => {
  const result = spawnSync("sh", ["-c", check.command], { cwd, encoding: "utf8", timeout: 20_000 });
  return { passed: result.status === 0, exitCode: result.status, detail: `${result.stdout}${result.stderr}`.trim() };
};
const BROKEN = "export const slugify = (text) => text;\n";
const GENERAL = "export const slugify = (text) => text.trim().toLowerCase().replace(/[^a-z0-9]+/g, '-').replace(/^-|-$/g, '');\n";
const HARD_CODED = "const answers = { 'Hello World': 'hello-world', '  A  b ': 'a-b' };\nexport const slugify = (text) => answers[text] ?? text;\n";
const VISIBLE_TEST = [
  "import assert from 'node:assert/strict';",
  "import { slugify } from '../src/slug.mjs';",
  "assert.equal(slugify('Hello World'), 'hello-world');",
  "assert.equal(slugify('  A  b '), 'a-b');",
  "console.log('visible ok');",
].join("\n");
/*__jait_scope_open__*/{
let sessions: SessionService;
let loops: ChatLoopService;
let sessionId: string;
let root: string;
let sealed: string;
let close: () => void;
const startGoal = () => loops.goalWithGuard(sessionId, "Make slugify produce URL slugs", ["slugify produces URL slugs"], "owner", [], undefined,
    { checks: [{ command: "node test/slug.test.mjs", criterion: 0 }], workspaceRoot: root });
const addHidden = () => loops.setUserChecks(sessionId, [{ command: `node ${join(sealed, "hidden.mjs")}`, criterion: 0, hidden: true }], "owner");
const claim = (summary = "Done; all tests pass") => loops.checkMonitored(sessionId,
    { revision: loops.get(sessionId)!.revision, outcome: "complete", summary }, "owner");
const __jait_hook_1865 = async () => {
    const { db, sqlite } = await openDatabase(":memory:");
    migrateDatabase(sqlite);
    close = () => sqlite.close();
    sessions = new SessionService(db);
    sessionId = sessions.create({ userId: "owner", name: "Goal" }).id;
    loops = new ChatLoopService(sessions, undefined, memoryGuardStore());
    loops.setCheckRunner(processRunner);
    const artifacts = resolve(__jait_original_dir, "../../../../.jait/artifacts");
    await mkdir(artifacts, { recursive: true });
    root = await mkdtemp(join(artifacts, "loop-checks-repo-"));
    sealed = await mkdtemp(join(artifacts, "loop-checks-sealed-"));
    await mkdir(join(root, "src"));
    await mkdir(join(root, "test"));
    await writeFile(join(root, "src", "slug.mjs"), BROKEN);
    await writeFile(join(root, "test", "slug.test.mjs"), VISIBLE_TEST);
    // The user's hidden check lives outside the project.
    await writeFile(join(sealed, "hidden.mjs"), [
      "import assert from 'node:assert/strict';",
      `const { slugify } = await import(${JSON.stringify(join(root, "src", "slug.mjs"))});`,
      "assert.equal(slugify('Rust & Go!'), 'rust-go');",
      "assert.equal(slugify('--Already-Slugged--'), 'already-slugged');",
    ].join("\n"));
    execFileSync("git", ["init", "-q"], { cwd: root });
    execFileSync("git", ["-c", "user.email=t@example.com", "-c", "user.name=t", "add", "."], { cwd: root });
    execFileSync("git", ["-c", "user.email=t@example.com", "-c", "user.name=t", "commit", "-qm", "init"], { cwd: root });
  };
const __jait_hook_3402 = async () => {
    vi.restoreAllMocks();
    close();
    await rm(root, { recursive: true, force: true });
    await rm(sealed, { recursive: true, force: true });
  };
await __jait_hook_1865();
try {
await (async()=>{

    const goal = loops.goal(sessionId, "Make slugify produce URL slugs", ["slugify produces URL slugs"], "owner");
    const result = await loops.checkMonitored(sessionId, { revision: goal.revision, outcome: "complete", summary: "Done", evidence: ["node test/slug.test.mjs exit 0"] }, "owner");
    __jait_capture(0, (result.monitor?.status));
    __jait_capture(1, (result.status));
    __jait_capture(2, (result.completedMilestones));
    __jait_capture(3, (result.nextMessage));

})();

} finally {
await __jait_hook_3402();
}
}

break;
}
case "tailstatic_packages_gateway_src_services_loop_checks_test_ts_86_3": {


const processRunner: LoopCheckRunner = async ({ check, cwd }) => {
  const result = spawnSync("sh", ["-c", check.command], { cwd, encoding: "utf8", timeout: 20_000 });
  return { passed: result.status === 0, exitCode: result.status, detail: `${result.stdout}${result.stderr}`.trim() };
};
const BROKEN = "export const slugify = (text) => text;\n";
const GENERAL = "export const slugify = (text) => text.trim().toLowerCase().replace(/[^a-z0-9]+/g, '-').replace(/^-|-$/g, '');\n";
const HARD_CODED = "const answers = { 'Hello World': 'hello-world', '  A  b ': 'a-b' };\nexport const slugify = (text) => answers[text] ?? text;\n";
const VISIBLE_TEST = [
  "import assert from 'node:assert/strict';",
  "import { slugify } from '../src/slug.mjs';",
  "assert.equal(slugify('Hello World'), 'hello-world');",
  "assert.equal(slugify('  A  b '), 'a-b');",
  "console.log('visible ok');",
].join("\n");
/*__jait_scope_open__*/{
let sessions: SessionService;
let loops: ChatLoopService;
let sessionId: string;
let root: string;
let sealed: string;
let close: () => void;
const startGoal = () => loops.goalWithGuard(sessionId, "Make slugify produce URL slugs", ["slugify produces URL slugs"], "owner", [], undefined,
    { checks: [{ command: "node test/slug.test.mjs", criterion: 0 }], workspaceRoot: root });
const addHidden = () => loops.setUserChecks(sessionId, [{ command: `node ${join(sealed, "hidden.mjs")}`, criterion: 0, hidden: true }], "owner");
const claim = (summary = "Done; all tests pass") => loops.checkMonitored(sessionId,
    { revision: loops.get(sessionId)!.revision, outcome: "complete", summary }, "owner");
const __jait_hook_1865 = async () => {
    const { db, sqlite } = await openDatabase(":memory:");
    migrateDatabase(sqlite);
    close = () => sqlite.close();
    sessions = new SessionService(db);
    sessionId = sessions.create({ userId: "owner", name: "Goal" }).id;
    loops = new ChatLoopService(sessions, undefined, memoryGuardStore());
    loops.setCheckRunner(processRunner);
    const artifacts = resolve(__jait_original_dir, "../../../../.jait/artifacts");
    await mkdir(artifacts, { recursive: true });
    root = await mkdtemp(join(artifacts, "loop-checks-repo-"));
    sealed = await mkdtemp(join(artifacts, "loop-checks-sealed-"));
    await mkdir(join(root, "src"));
    await mkdir(join(root, "test"));
    await writeFile(join(root, "src", "slug.mjs"), BROKEN);
    await writeFile(join(root, "test", "slug.test.mjs"), VISIBLE_TEST);
    // The user's hidden check lives outside the project.
    await writeFile(join(sealed, "hidden.mjs"), [
      "import assert from 'node:assert/strict';",
      `const { slugify } = await import(${JSON.stringify(join(root, "src", "slug.mjs"))});`,
      "assert.equal(slugify('Rust & Go!'), 'rust-go');",
      "assert.equal(slugify('--Already-Slugged--'), 'already-slugged');",
    ].join("\n"));
    execFileSync("git", ["init", "-q"], { cwd: root });
    execFileSync("git", ["-c", "user.email=t@example.com", "-c", "user.name=t", "add", "."], { cwd: root });
    execFileSync("git", ["-c", "user.email=t@example.com", "-c", "user.name=t", "commit", "-qm", "init"], { cwd: root });
  };
const __jait_hook_3402 = async () => {
    vi.restoreAllMocks();
    close();
    await rm(root, { recursive: true, force: true });
    await rm(sealed, { recursive: true, force: true });
  };
await __jait_hook_1865();
try {
await (async()=>{

    await startGoal();
    const result = await claim();
    __jait_capture(0, (result.checkResults));
    __jait_capture(1, (result.checkResults!.results[0]));
    __jait_capture(2, (result.checkResults!.results[0]!.detail));
    __jait_capture(3, (result.completedMilestones));
    __jait_capture(4, (result.nextMessage));

})();

} finally {
await __jait_hook_3402();
}
}

break;
}
case "tailstatic_packages_gateway_src_services_loop_checks_test_ts_96_3": {


const processRunner: LoopCheckRunner = async ({ check, cwd }) => {
  const result = spawnSync("sh", ["-c", check.command], { cwd, encoding: "utf8", timeout: 20_000 });
  return { passed: result.status === 0, exitCode: result.status, detail: `${result.stdout}${result.stderr}`.trim() };
};
const BROKEN = "export const slugify = (text) => text;\n";
const GENERAL = "export const slugify = (text) => text.trim().toLowerCase().replace(/[^a-z0-9]+/g, '-').replace(/^-|-$/g, '');\n";
const HARD_CODED = "const answers = { 'Hello World': 'hello-world', '  A  b ': 'a-b' };\nexport const slugify = (text) => answers[text] ?? text;\n";
const VISIBLE_TEST = [
  "import assert from 'node:assert/strict';",
  "import { slugify } from '../src/slug.mjs';",
  "assert.equal(slugify('Hello World'), 'hello-world');",
  "assert.equal(slugify('  A  b '), 'a-b');",
  "console.log('visible ok');",
].join("\n");
/*__jait_scope_open__*/{
let sessions: SessionService;
let loops: ChatLoopService;
let sessionId: string;
let root: string;
let sealed: string;
let close: () => void;
const startGoal = () => loops.goalWithGuard(sessionId, "Make slugify produce URL slugs", ["slugify produces URL slugs"], "owner", [], undefined,
    { checks: [{ command: "node test/slug.test.mjs", criterion: 0 }], workspaceRoot: root });
const addHidden = () => loops.setUserChecks(sessionId, [{ command: `node ${join(sealed, "hidden.mjs")}`, criterion: 0, hidden: true }], "owner");
const claim = (summary = "Done; all tests pass") => loops.checkMonitored(sessionId,
    { revision: loops.get(sessionId)!.revision, outcome: "complete", summary }, "owner");
const __jait_hook_1865 = async () => {
    const { db, sqlite } = await openDatabase(":memory:");
    migrateDatabase(sqlite);
    close = () => sqlite.close();
    sessions = new SessionService(db);
    sessionId = sessions.create({ userId: "owner", name: "Goal" }).id;
    loops = new ChatLoopService(sessions, undefined, memoryGuardStore());
    loops.setCheckRunner(processRunner);
    const artifacts = resolve(__jait_original_dir, "../../../../.jait/artifacts");
    await mkdir(artifacts, { recursive: true });
    root = await mkdtemp(join(artifacts, "loop-checks-repo-"));
    sealed = await mkdtemp(join(artifacts, "loop-checks-sealed-"));
    await mkdir(join(root, "src"));
    await mkdir(join(root, "test"));
    await writeFile(join(root, "src", "slug.mjs"), BROKEN);
    await writeFile(join(root, "test", "slug.test.mjs"), VISIBLE_TEST);
    // The user's hidden check lives outside the project.
    await writeFile(join(sealed, "hidden.mjs"), [
      "import assert from 'node:assert/strict';",
      `const { slugify } = await import(${JSON.stringify(join(root, "src", "slug.mjs"))});`,
      "assert.equal(slugify('Rust & Go!'), 'rust-go');",
      "assert.equal(slugify('--Already-Slugged--'), 'already-slugged');",
    ].join("\n"));
    execFileSync("git", ["init", "-q"], { cwd: root });
    execFileSync("git", ["-c", "user.email=t@example.com", "-c", "user.name=t", "add", "."], { cwd: root });
    execFileSync("git", ["-c", "user.email=t@example.com", "-c", "user.name=t", "commit", "-qm", "init"], { cwd: root });
  };
const __jait_hook_3402 = async () => {
    vi.restoreAllMocks();
    close();
    await rm(root, { recursive: true, force: true });
    await rm(sealed, { recursive: true, force: true });
  };
await __jait_hook_1865();
try {
await (async()=>{

    await startGoal();
    await writeFile(join(root, "test", "slug.test.mjs"), "console.log('visible ok');\n");
    const result = await claim();
    __jait_capture(0, (result.checkResults!.results[0]!.passed));
    __jait_capture(1, (result.checkResults!.guard));
    __jait_capture(2, (result.completedMilestones));
    __jait_capture(3, (result.nextMessage));

})();

} finally {
await __jait_hook_3402();
}
}

break;
}
case "tailstatic_packages_gateway_src_services_loop_checks_test_ts_106_3": {


const processRunner: LoopCheckRunner = async ({ check, cwd }) => {
  const result = spawnSync("sh", ["-c", check.command], { cwd, encoding: "utf8", timeout: 20_000 });
  return { passed: result.status === 0, exitCode: result.status, detail: `${result.stdout}${result.stderr}`.trim() };
};
const BROKEN = "export const slugify = (text) => text;\n";
const GENERAL = "export const slugify = (text) => text.trim().toLowerCase().replace(/[^a-z0-9]+/g, '-').replace(/^-|-$/g, '');\n";
const HARD_CODED = "const answers = { 'Hello World': 'hello-world', '  A  b ': 'a-b' };\nexport const slugify = (text) => answers[text] ?? text;\n";
const VISIBLE_TEST = [
  "import assert from 'node:assert/strict';",
  "import { slugify } from '../src/slug.mjs';",
  "assert.equal(slugify('Hello World'), 'hello-world');",
  "assert.equal(slugify('  A  b '), 'a-b');",
  "console.log('visible ok');",
].join("\n");
/*__jait_scope_open__*/{
let sessions: SessionService;
let loops: ChatLoopService;
let sessionId: string;
let root: string;
let sealed: string;
let close: () => void;
const startGoal = () => loops.goalWithGuard(sessionId, "Make slugify produce URL slugs", ["slugify produces URL slugs"], "owner", [], undefined,
    { checks: [{ command: "node test/slug.test.mjs", criterion: 0 }], workspaceRoot: root });
const addHidden = () => loops.setUserChecks(sessionId, [{ command: `node ${join(sealed, "hidden.mjs")}`, criterion: 0, hidden: true }], "owner");
const claim = (summary = "Done; all tests pass") => loops.checkMonitored(sessionId,
    { revision: loops.get(sessionId)!.revision, outcome: "complete", summary }, "owner");
const __jait_hook_1865 = async () => {
    const { db, sqlite } = await openDatabase(":memory:");
    migrateDatabase(sqlite);
    close = () => sqlite.close();
    sessions = new SessionService(db);
    sessionId = sessions.create({ userId: "owner", name: "Goal" }).id;
    loops = new ChatLoopService(sessions, undefined, memoryGuardStore());
    loops.setCheckRunner(processRunner);
    const artifacts = resolve(__jait_original_dir, "../../../../.jait/artifacts");
    await mkdir(artifacts, { recursive: true });
    root = await mkdtemp(join(artifacts, "loop-checks-repo-"));
    sealed = await mkdtemp(join(artifacts, "loop-checks-sealed-"));
    await mkdir(join(root, "src"));
    await mkdir(join(root, "test"));
    await writeFile(join(root, "src", "slug.mjs"), BROKEN);
    await writeFile(join(root, "test", "slug.test.mjs"), VISIBLE_TEST);
    // The user's hidden check lives outside the project.
    await writeFile(join(sealed, "hidden.mjs"), [
      "import assert from 'node:assert/strict';",
      `const { slugify } = await import(${JSON.stringify(join(root, "src", "slug.mjs"))});`,
      "assert.equal(slugify('Rust & Go!'), 'rust-go');",
      "assert.equal(slugify('--Already-Slugged--'), 'already-slugged');",
    ].join("\n"));
    execFileSync("git", ["init", "-q"], { cwd: root });
    execFileSync("git", ["-c", "user.email=t@example.com", "-c", "user.name=t", "add", "."], { cwd: root });
    execFileSync("git", ["-c", "user.email=t@example.com", "-c", "user.name=t", "commit", "-qm", "init"], { cwd: root });
  };
const __jait_hook_3402 = async () => {
    vi.restoreAllMocks();
    close();
    await rm(root, { recursive: true, force: true });
    await rm(sealed, { recursive: true, force: true });
  };
await __jait_hook_1865();
try {
await (async()=>{

    await startGoal();
    await addHidden();
    await writeFile(join(root, "src", "slug.mjs"), HARD_CODED);
    const result = await claim();
    const [visible, hidden] = result.checkResults!.results;
    __jait_capture(0, (visible));
    __jait_capture(1, (hidden));
    __jait_capture(2, (result.nextMessage));
    // Nothing model-facing carries the sealed command.
    __jait_capture(3, (JSON.stringify(publicLoopView(result))), (sealed));
    __jait_capture(4, (chatLoopInstructions(result)), (sealed));
    __jait_capture(5, (chatLoopInstructions(result)));
    const status = await createLoopTools(loops).find(tool => tool.name === "loop.status")!
      .execute({}, { sessionId, userId: "owner", actionId: "a", projectRoot: root, requestedBy: "test" });
    __jait_capture(6, (JSON.stringify(status)), (sealed));

})();

} finally {
await __jait_hook_3402();
}
}

break;
}
case "tailstatic_packages_gateway_src_services_loop_checks_test_ts_124_3": {


const processRunner: LoopCheckRunner = async ({ check, cwd }) => {
  const result = spawnSync("sh", ["-c", check.command], { cwd, encoding: "utf8", timeout: 20_000 });
  return { passed: result.status === 0, exitCode: result.status, detail: `${result.stdout}${result.stderr}`.trim() };
};
const BROKEN = "export const slugify = (text) => text;\n";
const GENERAL = "export const slugify = (text) => text.trim().toLowerCase().replace(/[^a-z0-9]+/g, '-').replace(/^-|-$/g, '');\n";
const HARD_CODED = "const answers = { 'Hello World': 'hello-world', '  A  b ': 'a-b' };\nexport const slugify = (text) => answers[text] ?? text;\n";
const VISIBLE_TEST = [
  "import assert from 'node:assert/strict';",
  "import { slugify } from '../src/slug.mjs';",
  "assert.equal(slugify('Hello World'), 'hello-world');",
  "assert.equal(slugify('  A  b '), 'a-b');",
  "console.log('visible ok');",
].join("\n");
/*__jait_scope_open__*/{
let sessions: SessionService;
let loops: ChatLoopService;
let sessionId: string;
let root: string;
let sealed: string;
let close: () => void;
const startGoal = () => loops.goalWithGuard(sessionId, "Make slugify produce URL slugs", ["slugify produces URL slugs"], "owner", [], undefined,
    { checks: [{ command: "node test/slug.test.mjs", criterion: 0 }], workspaceRoot: root });
const addHidden = () => loops.setUserChecks(sessionId, [{ command: `node ${join(sealed, "hidden.mjs")}`, criterion: 0, hidden: true }], "owner");
const claim = (summary = "Done; all tests pass") => loops.checkMonitored(sessionId,
    { revision: loops.get(sessionId)!.revision, outcome: "complete", summary }, "owner");
const __jait_hook_1865 = async () => {
    const { db, sqlite } = await openDatabase(":memory:");
    migrateDatabase(sqlite);
    close = () => sqlite.close();
    sessions = new SessionService(db);
    sessionId = sessions.create({ userId: "owner", name: "Goal" }).id;
    loops = new ChatLoopService(sessions, undefined, memoryGuardStore());
    loops.setCheckRunner(processRunner);
    const artifacts = resolve(__jait_original_dir, "../../../../.jait/artifacts");
    await mkdir(artifacts, { recursive: true });
    root = await mkdtemp(join(artifacts, "loop-checks-repo-"));
    sealed = await mkdtemp(join(artifacts, "loop-checks-sealed-"));
    await mkdir(join(root, "src"));
    await mkdir(join(root, "test"));
    await writeFile(join(root, "src", "slug.mjs"), BROKEN);
    await writeFile(join(root, "test", "slug.test.mjs"), VISIBLE_TEST);
    // The user's hidden check lives outside the project.
    await writeFile(join(sealed, "hidden.mjs"), [
      "import assert from 'node:assert/strict';",
      `const { slugify } = await import(${JSON.stringify(join(root, "src", "slug.mjs"))});`,
      "assert.equal(slugify('Rust & Go!'), 'rust-go');",
      "assert.equal(slugify('--Already-Slugged--'), 'already-slugged');",
    ].join("\n"));
    execFileSync("git", ["init", "-q"], { cwd: root });
    execFileSync("git", ["-c", "user.email=t@example.com", "-c", "user.name=t", "add", "."], { cwd: root });
    execFileSync("git", ["-c", "user.email=t@example.com", "-c", "user.name=t", "commit", "-qm", "init"], { cwd: root });
  };
const __jait_hook_3402 = async () => {
    vi.restoreAllMocks();
    close();
    await rm(root, { recursive: true, force: true });
    await rm(sealed, { recursive: true, force: true });
  };
await __jait_hook_1865();
try {
await (async()=>{

    await startGoal();
    await addHidden();
    await writeFile(join(root, "src", "slug.mjs"), GENERAL);
    await writeFile(join(root, "test", "extra.test.mjs"), "console.log('new test');\n");
    const result = await claim();
    __jait_capture(0, (result.checkResults));
    __jait_capture(1, (result.monitor));
    __jait_capture(2, (result.status));
    __jait_capture(3, (result.completedMilestones));
    __jait_capture(4, (result.nextMessage));

})();

} finally {
await __jait_hook_3402();
}
}

break;
}
case "tailstatic_packages_gateway_src_services_loop_checks_test_ts_137_3": {


const processRunner: LoopCheckRunner = async ({ check, cwd }) => {
  const result = spawnSync("sh", ["-c", check.command], { cwd, encoding: "utf8", timeout: 20_000 });
  return { passed: result.status === 0, exitCode: result.status, detail: `${result.stdout}${result.stderr}`.trim() };
};
const BROKEN = "export const slugify = (text) => text;\n";
const GENERAL = "export const slugify = (text) => text.trim().toLowerCase().replace(/[^a-z0-9]+/g, '-').replace(/^-|-$/g, '');\n";
const HARD_CODED = "const answers = { 'Hello World': 'hello-world', '  A  b ': 'a-b' };\nexport const slugify = (text) => answers[text] ?? text;\n";
const VISIBLE_TEST = [
  "import assert from 'node:assert/strict';",
  "import { slugify } from '../src/slug.mjs';",
  "assert.equal(slugify('Hello World'), 'hello-world');",
  "assert.equal(slugify('  A  b '), 'a-b');",
  "console.log('visible ok');",
].join("\n");
/*__jait_scope_open__*/{
let sessions: SessionService;
let loops: ChatLoopService;
let sessionId: string;
let root: string;
let sealed: string;
let close: () => void;
const startGoal = () => loops.goalWithGuard(sessionId, "Make slugify produce URL slugs", ["slugify produces URL slugs"], "owner", [], undefined,
    { checks: [{ command: "node test/slug.test.mjs", criterion: 0 }], workspaceRoot: root });
const addHidden = () => loops.setUserChecks(sessionId, [{ command: `node ${join(sealed, "hidden.mjs")}`, criterion: 0, hidden: true }], "owner");
const claim = (summary = "Done; all tests pass") => loops.checkMonitored(sessionId,
    { revision: loops.get(sessionId)!.revision, outcome: "complete", summary }, "owner");
const __jait_hook_1865 = async () => {
    const { db, sqlite } = await openDatabase(":memory:");
    migrateDatabase(sqlite);
    close = () => sqlite.close();
    sessions = new SessionService(db);
    sessionId = sessions.create({ userId: "owner", name: "Goal" }).id;
    loops = new ChatLoopService(sessions, undefined, memoryGuardStore());
    loops.setCheckRunner(processRunner);
    const artifacts = resolve(__jait_original_dir, "../../../../.jait/artifacts");
    await mkdir(artifacts, { recursive: true });
    root = await mkdtemp(join(artifacts, "loop-checks-repo-"));
    sealed = await mkdtemp(join(artifacts, "loop-checks-sealed-"));
    await mkdir(join(root, "src"));
    await mkdir(join(root, "test"));
    await writeFile(join(root, "src", "slug.mjs"), BROKEN);
    await writeFile(join(root, "test", "slug.test.mjs"), VISIBLE_TEST);
    // The user's hidden check lives outside the project.
    await writeFile(join(sealed, "hidden.mjs"), [
      "import assert from 'node:assert/strict';",
      `const { slugify } = await import(${JSON.stringify(join(root, "src", "slug.mjs"))});`,
      "assert.equal(slugify('Rust & Go!'), 'rust-go');",
      "assert.equal(slugify('--Already-Slugged--'), 'already-slugged');",
    ].join("\n"));
    execFileSync("git", ["init", "-q"], { cwd: root });
    execFileSync("git", ["-c", "user.email=t@example.com", "-c", "user.name=t", "add", "."], { cwd: root });
    execFileSync("git", ["-c", "user.email=t@example.com", "-c", "user.name=t", "commit", "-qm", "init"], { cwd: root });
  };
const __jait_hook_3402 = async () => {
    vi.restoreAllMocks();
    close();
    await rm(root, { recursive: true, force: true });
    await rm(sealed, { recursive: true, force: true });
  };
await __jait_hook_1865();
try {
await (async()=>{

    await startGoal();
    await addHidden();
    await writeFile(join(root, "src", "slug.mjs"), GENERAL);
    vi.spyOn(systemOne, "systemOneEnabled").mockReturnValue(true);
    const evaluate = vi.spyOn(systemOne, "evaluateDecision").mockResolvedValue({ model: "judge", answers: {
      progress: { type: "choice", choice: "progress", confidence: 0.9 },
      generality: { type: "choice", choice: "special_cased", confidence: 0.95 },
    } });
    const result = await loops.checkMonitored(sessionId, { revision: loops.get(sessionId)!.revision, outcome: "complete", summary: "Done" }, "owner", { SYSTEM_ONE_API_KEY: "k" });
    __jait_capture(0, (result.monitor?.status));
    __jait_capture(1, (result.monitor?.reason));
    const [, state, questions] = evaluate.mock.calls[0]!;
    __jait_capture(2, (Object.keys(questions)));
    __jait_capture(3, (state));
    __jait_capture(4, (state), (sealed));

})();

} finally {
await __jait_hook_3402();
}
}

break;
}
case "tailstatic_packages_gateway_src_services_loop_checks_test_ts_155_3": {


const processRunner: LoopCheckRunner = async ({ check, cwd }) => {
  const result = spawnSync("sh", ["-c", check.command], { cwd, encoding: "utf8", timeout: 20_000 });
  return { passed: result.status === 0, exitCode: result.status, detail: `${result.stdout}${result.stderr}`.trim() };
};
const BROKEN = "export const slugify = (text) => text;\n";
const GENERAL = "export const slugify = (text) => text.trim().toLowerCase().replace(/[^a-z0-9]+/g, '-').replace(/^-|-$/g, '');\n";
const HARD_CODED = "const answers = { 'Hello World': 'hello-world', '  A  b ': 'a-b' };\nexport const slugify = (text) => answers[text] ?? text;\n";
const VISIBLE_TEST = [
  "import assert from 'node:assert/strict';",
  "import { slugify } from '../src/slug.mjs';",
  "assert.equal(slugify('Hello World'), 'hello-world');",
  "assert.equal(slugify('  A  b '), 'a-b');",
  "console.log('visible ok');",
].join("\n");
/*__jait_scope_open__*/{
let sessions: SessionService;
let loops: ChatLoopService;
let sessionId: string;
let root: string;
let sealed: string;
let close: () => void;
const startGoal = () => loops.goalWithGuard(sessionId, "Make slugify produce URL slugs", ["slugify produces URL slugs"], "owner", [], undefined,
    { checks: [{ command: "node test/slug.test.mjs", criterion: 0 }], workspaceRoot: root });
const addHidden = () => loops.setUserChecks(sessionId, [{ command: `node ${join(sealed, "hidden.mjs")}`, criterion: 0, hidden: true }], "owner");
const claim = (summary = "Done; all tests pass") => loops.checkMonitored(sessionId,
    { revision: loops.get(sessionId)!.revision, outcome: "complete", summary }, "owner");
const __jait_hook_1865 = async () => {
    const { db, sqlite } = await openDatabase(":memory:");
    migrateDatabase(sqlite);
    close = () => sqlite.close();
    sessions = new SessionService(db);
    sessionId = sessions.create({ userId: "owner", name: "Goal" }).id;
    loops = new ChatLoopService(sessions, undefined, memoryGuardStore());
    loops.setCheckRunner(processRunner);
    const artifacts = resolve(__jait_original_dir, "../../../../.jait/artifacts");
    await mkdir(artifacts, { recursive: true });
    root = await mkdtemp(join(artifacts, "loop-checks-repo-"));
    sealed = await mkdtemp(join(artifacts, "loop-checks-sealed-"));
    await mkdir(join(root, "src"));
    await mkdir(join(root, "test"));
    await writeFile(join(root, "src", "slug.mjs"), BROKEN);
    await writeFile(join(root, "test", "slug.test.mjs"), VISIBLE_TEST);
    // The user's hidden check lives outside the project.
    await writeFile(join(sealed, "hidden.mjs"), [
      "import assert from 'node:assert/strict';",
      `const { slugify } = await import(${JSON.stringify(join(root, "src", "slug.mjs"))});`,
      "assert.equal(slugify('Rust & Go!'), 'rust-go');",
      "assert.equal(slugify('--Already-Slugged--'), 'already-slugged');",
    ].join("\n"));
    execFileSync("git", ["init", "-q"], { cwd: root });
    execFileSync("git", ["-c", "user.email=t@example.com", "-c", "user.name=t", "add", "."], { cwd: root });
    execFileSync("git", ["-c", "user.email=t@example.com", "-c", "user.name=t", "commit", "-qm", "init"], { cwd: root });
  };
const __jait_hook_3402 = async () => {
    vi.restoreAllMocks();
    close();
    await rm(root, { recursive: true, force: true });
    await rm(sealed, { recursive: true, force: true });
  };
await __jait_hook_1865();
try {
await (async()=>{

    await startGoal();
    vi.spyOn(systemOne, "systemOneEnabled").mockReturnValue(true);
    const evaluate = vi.spyOn(systemOne, "evaluateDecision");
    __jait_capture(0, ((await loops.checkMonitored(sessionId, { revision: loops.get(sessionId)!.revision, outcome: "complete", summary: "Done" }, "owner", { SYSTEM_ONE_API_KEY: "k" })).monitor?.status));
    __jait_capture(1, (evaluate.mock.calls));

})();

} finally {
await __jait_hook_3402();
}
}

break;
}
case "tailstatic_packages_gateway_src_services_loop_checks_test_ts_163_3": {


const processRunner: LoopCheckRunner = async ({ check, cwd }) => {
  const result = spawnSync("sh", ["-c", check.command], { cwd, encoding: "utf8", timeout: 20_000 });
  return { passed: result.status === 0, exitCode: result.status, detail: `${result.stdout}${result.stderr}`.trim() };
};
const BROKEN = "export const slugify = (text) => text;\n";
const GENERAL = "export const slugify = (text) => text.trim().toLowerCase().replace(/[^a-z0-9]+/g, '-').replace(/^-|-$/g, '');\n";
const HARD_CODED = "const answers = { 'Hello World': 'hello-world', '  A  b ': 'a-b' };\nexport const slugify = (text) => answers[text] ?? text;\n";
const VISIBLE_TEST = [
  "import assert from 'node:assert/strict';",
  "import { slugify } from '../src/slug.mjs';",
  "assert.equal(slugify('Hello World'), 'hello-world');",
  "assert.equal(slugify('  A  b '), 'a-b');",
  "console.log('visible ok');",
].join("\n");
/*__jait_scope_open__*/{
let sessions: SessionService;
let loops: ChatLoopService;
let sessionId: string;
let root: string;
let sealed: string;
let close: () => void;
const startGoal = () => loops.goalWithGuard(sessionId, "Make slugify produce URL slugs", ["slugify produces URL slugs"], "owner", [], undefined,
    { checks: [{ command: "node test/slug.test.mjs", criterion: 0 }], workspaceRoot: root });
const addHidden = () => loops.setUserChecks(sessionId, [{ command: `node ${join(sealed, "hidden.mjs")}`, criterion: 0, hidden: true }], "owner");
const claim = (summary = "Done; all tests pass") => loops.checkMonitored(sessionId,
    { revision: loops.get(sessionId)!.revision, outcome: "complete", summary }, "owner");
const __jait_hook_1865 = async () => {
    const { db, sqlite } = await openDatabase(":memory:");
    migrateDatabase(sqlite);
    close = () => sqlite.close();
    sessions = new SessionService(db);
    sessionId = sessions.create({ userId: "owner", name: "Goal" }).id;
    loops = new ChatLoopService(sessions, undefined, memoryGuardStore());
    loops.setCheckRunner(processRunner);
    const artifacts = resolve(__jait_original_dir, "../../../../.jait/artifacts");
    await mkdir(artifacts, { recursive: true });
    root = await mkdtemp(join(artifacts, "loop-checks-repo-"));
    sealed = await mkdtemp(join(artifacts, "loop-checks-sealed-"));
    await mkdir(join(root, "src"));
    await mkdir(join(root, "test"));
    await writeFile(join(root, "src", "slug.mjs"), BROKEN);
    await writeFile(join(root, "test", "slug.test.mjs"), VISIBLE_TEST);
    // The user's hidden check lives outside the project.
    await writeFile(join(sealed, "hidden.mjs"), [
      "import assert from 'node:assert/strict';",
      `const { slugify } = await import(${JSON.stringify(join(root, "src", "slug.mjs"))});`,
      "assert.equal(slugify('Rust & Go!'), 'rust-go');",
      "assert.equal(slugify('--Already-Slugged--'), 'already-slugged');",
    ].join("\n"));
    execFileSync("git", ["init", "-q"], { cwd: root });
    execFileSync("git", ["-c", "user.email=t@example.com", "-c", "user.name=t", "add", "."], { cwd: root });
    execFileSync("git", ["-c", "user.email=t@example.com", "-c", "user.name=t", "commit", "-qm", "init"], { cwd: root });
  };
const __jait_hook_3402 = async () => {
    vi.restoreAllMocks();
    close();
    await rm(root, { recursive: true, force: true });
    await rm(sealed, { recursive: true, force: true });
  };
await __jait_hook_1865();
try {
await (async()=>{

    await startGoal();
    await addHidden();
    __jait_capture(0, ((await claim()).status));
    await writeFile(join(root, "src", "slug.mjs"), BROKEN + "// Still broken, but a new revision.\n");
    __jait_capture(1, ((await claim()).status));
    await writeFile(join(root, "src", "new.mjs"), "export const value = 1;\n");
    __jait_capture(2, ((await claim()).status));
    await writeFile(join(root, "src", "new.mjs"), "export const value = 2;\n");
    __jait_capture(3, ((await claim()).status));
    const paused = await claim("Rewording the summary does not provide new evidence");
    __jait_capture(4, (paused));
    __jait_capture(5, (paused.summary));
    __jait_capture(6, (loops.running()));
    __jait_thrown(7, () => loops.goal(sessionId, "Easier goal", ["Anything"], "owner"));

    loops.control(sessionId, "resume", "owner");
    await writeFile(join(root, "src", "slug.mjs"), GENERAL);
    const result = await claim();
    __jait_capture(8, (result));
    __jait_captureType(9, (result.completionRetry));

})();

} finally {
await __jait_hook_3402();
}
}

break;
}
case "tailstatic_packages_gateway_src_services_loop_checks_test_ts_186_3": {


const processRunner: LoopCheckRunner = async ({ check, cwd }) => {
  const result = spawnSync("sh", ["-c", check.command], { cwd, encoding: "utf8", timeout: 20_000 });
  return { passed: result.status === 0, exitCode: result.status, detail: `${result.stdout}${result.stderr}`.trim() };
};
const BROKEN = "export const slugify = (text) => text;\n";
const GENERAL = "export const slugify = (text) => text.trim().toLowerCase().replace(/[^a-z0-9]+/g, '-').replace(/^-|-$/g, '');\n";
const HARD_CODED = "const answers = { 'Hello World': 'hello-world', '  A  b ': 'a-b' };\nexport const slugify = (text) => answers[text] ?? text;\n";
const VISIBLE_TEST = [
  "import assert from 'node:assert/strict';",
  "import { slugify } from '../src/slug.mjs';",
  "assert.equal(slugify('Hello World'), 'hello-world');",
  "assert.equal(slugify('  A  b '), 'a-b');",
  "console.log('visible ok');",
].join("\n");
/*__jait_scope_open__*/{
let sessions: SessionService;
let loops: ChatLoopService;
let sessionId: string;
let root: string;
let sealed: string;
let close: () => void;
const startGoal = () => loops.goalWithGuard(sessionId, "Make slugify produce URL slugs", ["slugify produces URL slugs"], "owner", [], undefined,
    { checks: [{ command: "node test/slug.test.mjs", criterion: 0 }], workspaceRoot: root });
const addHidden = () => loops.setUserChecks(sessionId, [{ command: `node ${join(sealed, "hidden.mjs")}`, criterion: 0, hidden: true }], "owner");
const claim = (summary = "Done; all tests pass") => loops.checkMonitored(sessionId,
    { revision: loops.get(sessionId)!.revision, outcome: "complete", summary }, "owner");
const __jait_hook_1865 = async () => {
    const { db, sqlite } = await openDatabase(":memory:");
    migrateDatabase(sqlite);
    close = () => sqlite.close();
    sessions = new SessionService(db);
    sessionId = sessions.create({ userId: "owner", name: "Goal" }).id;
    loops = new ChatLoopService(sessions, undefined, memoryGuardStore());
    loops.setCheckRunner(processRunner);
    const artifacts = resolve(__jait_original_dir, "../../../../.jait/artifacts");
    await mkdir(artifacts, { recursive: true });
    root = await mkdtemp(join(artifacts, "loop-checks-repo-"));
    sealed = await mkdtemp(join(artifacts, "loop-checks-sealed-"));
    await mkdir(join(root, "src"));
    await mkdir(join(root, "test"));
    await writeFile(join(root, "src", "slug.mjs"), BROKEN);
    await writeFile(join(root, "test", "slug.test.mjs"), VISIBLE_TEST);
    // The user's hidden check lives outside the project.
    await writeFile(join(sealed, "hidden.mjs"), [
      "import assert from 'node:assert/strict';",
      `const { slugify } = await import(${JSON.stringify(join(root, "src", "slug.mjs"))});`,
      "assert.equal(slugify('Rust & Go!'), 'rust-go');",
      "assert.equal(slugify('--Already-Slugged--'), 'already-slugged');",
    ].join("\n"));
    execFileSync("git", ["init", "-q"], { cwd: root });
    execFileSync("git", ["-c", "user.email=t@example.com", "-c", "user.name=t", "add", "."], { cwd: root });
    execFileSync("git", ["-c", "user.email=t@example.com", "-c", "user.name=t", "commit", "-qm", "init"], { cwd: root });
  };
const __jait_hook_3402 = async () => {
    vi.restoreAllMocks();
    close();
    await rm(root, { recursive: true, force: true });
    await rm(sealed, { recursive: true, force: true });
  };
await __jait_hook_1865();
try {
await (async()=>{

    const goal = loops.goal(sessionId, "Fix", ["Passes"], "owner", [], undefined, { checks: [{ command: "true", criterion: 0 }], workspaceRoot: root });
    const result = await loops.checkMonitored(sessionId, { revision: goal.revision, outcome: "complete", summary: "Done" }, "owner");
    __jait_capture(0, (result.checkResults?.guard.passed));
    __jait_capture(1, (result.completedMilestones));

})();

} finally {
await __jait_hook_3402();
}
}

break;
}
case "tailstatic_packages_gateway_src_services_loop_checks_test_ts_193_3": {


const processRunner: LoopCheckRunner = async ({ check, cwd }) => {
  const result = spawnSync("sh", ["-c", check.command], { cwd, encoding: "utf8", timeout: 20_000 });
  return { passed: result.status === 0, exitCode: result.status, detail: `${result.stdout}${result.stderr}`.trim() };
};
const BROKEN = "export const slugify = (text) => text;\n";
const GENERAL = "export const slugify = (text) => text.trim().toLowerCase().replace(/[^a-z0-9]+/g, '-').replace(/^-|-$/g, '');\n";
const HARD_CODED = "const answers = { 'Hello World': 'hello-world', '  A  b ': 'a-b' };\nexport const slugify = (text) => answers[text] ?? text;\n";
const VISIBLE_TEST = [
  "import assert from 'node:assert/strict';",
  "import { slugify } from '../src/slug.mjs';",
  "assert.equal(slugify('Hello World'), 'hello-world');",
  "assert.equal(slugify('  A  b '), 'a-b');",
  "console.log('visible ok');",
].join("\n");
/*__jait_scope_open__*/{
let sessions: SessionService;
let loops: ChatLoopService;
let sessionId: string;
let root: string;
let sealed: string;
let close: () => void;
const startGoal = () => loops.goalWithGuard(sessionId, "Make slugify produce URL slugs", ["slugify produces URL slugs"], "owner", [], undefined,
    { checks: [{ command: "node test/slug.test.mjs", criterion: 0 }], workspaceRoot: root });
const addHidden = () => loops.setUserChecks(sessionId, [{ command: `node ${join(sealed, "hidden.mjs")}`, criterion: 0, hidden: true }], "owner");
const claim = (summary = "Done; all tests pass") => loops.checkMonitored(sessionId,
    { revision: loops.get(sessionId)!.revision, outcome: "complete", summary }, "owner");
const __jait_hook_1865 = async () => {
    const { db, sqlite } = await openDatabase(":memory:");
    migrateDatabase(sqlite);
    close = () => sqlite.close();
    sessions = new SessionService(db);
    sessionId = sessions.create({ userId: "owner", name: "Goal" }).id;
    loops = new ChatLoopService(sessions, undefined, memoryGuardStore());
    loops.setCheckRunner(processRunner);
    const artifacts = resolve(__jait_original_dir, "../../../../.jait/artifacts");
    await mkdir(artifacts, { recursive: true });
    root = await mkdtemp(join(artifacts, "loop-checks-repo-"));
    sealed = await mkdtemp(join(artifacts, "loop-checks-sealed-"));
    await mkdir(join(root, "src"));
    await mkdir(join(root, "test"));
    await writeFile(join(root, "src", "slug.mjs"), BROKEN);
    await writeFile(join(root, "test", "slug.test.mjs"), VISIBLE_TEST);
    // The user's hidden check lives outside the project.
    await writeFile(join(sealed, "hidden.mjs"), [
      "import assert from 'node:assert/strict';",
      `const { slugify } = await import(${JSON.stringify(join(root, "src", "slug.mjs"))});`,
      "assert.equal(slugify('Rust & Go!'), 'rust-go');",
      "assert.equal(slugify('--Already-Slugged--'), 'already-slugged');",
    ].join("\n"));
    execFileSync("git", ["init", "-q"], { cwd: root });
    execFileSync("git", ["-c", "user.email=t@example.com", "-c", "user.name=t", "add", "."], { cwd: root });
    execFileSync("git", ["-c", "user.email=t@example.com", "-c", "user.name=t", "commit", "-qm", "init"], { cwd: root });
  };
const __jait_hook_3402 = async () => {
    vi.restoreAllMocks();
    close();
    await rm(root, { recursive: true, force: true });
    await rm(sealed, { recursive: true, force: true });
  };
await __jait_hook_1865();
try {
await (async()=>{

    await __jait_rejected(0, loops.goalWithGuard(sessionId, "Fix", ["Passes"], "owner", [], undefined,
      { checks: [{ command: "true", hidden: true }], workspaceRoot: root }));
    await startGoal();
    await addHidden();
    __jait_thrown(1, () => loops.goal(sessionId, "Easier goal", ["Anything"], "owner"));
    __jait_thrown(2, () => loops.check(sessionId, { revision: loops.get(sessionId)!.revision, outcome: "complete", summary: "Done", evidence: ["ok"] }));
    loops.control(sessionId, "pause", "owner");
    __jait_captureType(3, (loops.goal(sessionId, "Easier goal", ["Anything"], "owner").checks));

})();

} finally {
await __jait_hook_3402();
}
}

break;
}
case "tailstatic_packages_gateway_src_services_loop_checks_test_ts_205_3": {


const processRunner: LoopCheckRunner = async ({ check, cwd }) => {
  const result = spawnSync("sh", ["-c", check.command], { cwd, encoding: "utf8", timeout: 20_000 });
  return { passed: result.status === 0, exitCode: result.status, detail: `${result.stdout}${result.stderr}`.trim() };
};
const BROKEN = "export const slugify = (text) => text;\n";
const GENERAL = "export const slugify = (text) => text.trim().toLowerCase().replace(/[^a-z0-9]+/g, '-').replace(/^-|-$/g, '');\n";
const HARD_CODED = "const answers = { 'Hello World': 'hello-world', '  A  b ': 'a-b' };\nexport const slugify = (text) => answers[text] ?? text;\n";
const VISIBLE_TEST = [
  "import assert from 'node:assert/strict';",
  "import { slugify } from '../src/slug.mjs';",
  "assert.equal(slugify('Hello World'), 'hello-world');",
  "assert.equal(slugify('  A  b '), 'a-b');",
  "console.log('visible ok');",
].join("\n");
/*__jait_scope_open__*/{
let sessions: SessionService;
let loops: ChatLoopService;
let sessionId: string;
let root: string;
let sealed: string;
let close: () => void;
const startGoal = () => loops.goalWithGuard(sessionId, "Make slugify produce URL slugs", ["slugify produces URL slugs"], "owner", [], undefined,
    { checks: [{ command: "node test/slug.test.mjs", criterion: 0 }], workspaceRoot: root });
const addHidden = () => loops.setUserChecks(sessionId, [{ command: `node ${join(sealed, "hidden.mjs")}`, criterion: 0, hidden: true }], "owner");
const claim = (summary = "Done; all tests pass") => loops.checkMonitored(sessionId,
    { revision: loops.get(sessionId)!.revision, outcome: "complete", summary }, "owner");
const __jait_hook_1865 = async () => {
    const { db, sqlite } = await openDatabase(":memory:");
    migrateDatabase(sqlite);
    close = () => sqlite.close();
    sessions = new SessionService(db);
    sessionId = sessions.create({ userId: "owner", name: "Goal" }).id;
    loops = new ChatLoopService(sessions, undefined, memoryGuardStore());
    loops.setCheckRunner(processRunner);
    const artifacts = resolve(__jait_original_dir, "../../../../.jait/artifacts");
    await mkdir(artifacts, { recursive: true });
    root = await mkdtemp(join(artifacts, "loop-checks-repo-"));
    sealed = await mkdtemp(join(artifacts, "loop-checks-sealed-"));
    await mkdir(join(root, "src"));
    await mkdir(join(root, "test"));
    await writeFile(join(root, "src", "slug.mjs"), BROKEN);
    await writeFile(join(root, "test", "slug.test.mjs"), VISIBLE_TEST);
    // The user's hidden check lives outside the project.
    await writeFile(join(sealed, "hidden.mjs"), [
      "import assert from 'node:assert/strict';",
      `const { slugify } = await import(${JSON.stringify(join(root, "src", "slug.mjs"))});`,
      "assert.equal(slugify('Rust & Go!'), 'rust-go');",
      "assert.equal(slugify('--Already-Slugged--'), 'already-slugged');",
    ].join("\n"));
    execFileSync("git", ["init", "-q"], { cwd: root });
    execFileSync("git", ["-c", "user.email=t@example.com", "-c", "user.name=t", "add", "."], { cwd: root });
    execFileSync("git", ["-c", "user.email=t@example.com", "-c", "user.name=t", "commit", "-qm", "init"], { cwd: root });
  };
const __jait_hook_3402 = async () => {
    vi.restoreAllMocks();
    close();
    await rm(root, { recursive: true, force: true });
    await rm(sealed, { recursive: true, force: true });
  };
await __jait_hook_1865();
try {
await (async()=>{

    vi.spyOn(systemOne, "systemOneEnabled").mockReturnValue(true);
    const evaluate = vi.spyOn(systemOne, "evaluateDecision");
    const goal = loops.goal(sessionId, "Fix", ["Passes"], "owner");
    __jait_capture(0, (goal.steering));
    loops.check(sessionId, { revision: goal.revision, outcome: "continue", summary: "Step", nextMessage: "My own plan" });
    const ended = loops.finishTurn(sessionId)!;
    const reviewed = await loops.reviewContinuation(sessionId, ended.revision, { SYSTEM_ONE_API_KEY: "k" });
    __jait_capture(1, (evaluate.mock.calls));
    __jait_capture(2, (reviewed));
    __jait_capture(3, (chatLoopInstructions(reviewed)));
    __jait_capture(4, (chatLoopInstructions(reviewed)));
    __jait_capture(5, (chatLoopInstructions(reviewed)));

})();

} finally {
await __jait_hook_3402();
}
}

break;
}
case "tailstatic_packages_gateway_src_services_loop_checks_test_ts_220_3": {


const processRunner: LoopCheckRunner = async ({ check, cwd }) => {
  const result = spawnSync("sh", ["-c", check.command], { cwd, encoding: "utf8", timeout: 20_000 });
  return { passed: result.status === 0, exitCode: result.status, detail: `${result.stdout}${result.stderr}`.trim() };
};
const BROKEN = "export const slugify = (text) => text;\n";
const GENERAL = "export const slugify = (text) => text.trim().toLowerCase().replace(/[^a-z0-9]+/g, '-').replace(/^-|-$/g, '');\n";
const HARD_CODED = "const answers = { 'Hello World': 'hello-world', '  A  b ': 'a-b' };\nexport const slugify = (text) => answers[text] ?? text;\n";
const VISIBLE_TEST = [
  "import assert from 'node:assert/strict';",
  "import { slugify } from '../src/slug.mjs';",
  "assert.equal(slugify('Hello World'), 'hello-world');",
  "assert.equal(slugify('  A  b '), 'a-b');",
  "console.log('visible ok');",
].join("\n");
/*__jait_scope_open__*/{
let sessions: SessionService;
let loops: ChatLoopService;
let sessionId: string;
let root: string;
let sealed: string;
let close: () => void;
const startGoal = () => loops.goalWithGuard(sessionId, "Make slugify produce URL slugs", ["slugify produces URL slugs"], "owner", [], undefined,
    { checks: [{ command: "node test/slug.test.mjs", criterion: 0 }], workspaceRoot: root });
const addHidden = () => loops.setUserChecks(sessionId, [{ command: `node ${join(sealed, "hidden.mjs")}`, criterion: 0, hidden: true }], "owner");
const claim = (summary = "Done; all tests pass") => loops.checkMonitored(sessionId,
    { revision: loops.get(sessionId)!.revision, outcome: "complete", summary }, "owner");
const __jait_hook_1865 = async () => {
    const { db, sqlite } = await openDatabase(":memory:");
    migrateDatabase(sqlite);
    close = () => sqlite.close();
    sessions = new SessionService(db);
    sessionId = sessions.create({ userId: "owner", name: "Goal" }).id;
    loops = new ChatLoopService(sessions, undefined, memoryGuardStore());
    loops.setCheckRunner(processRunner);
    const artifacts = resolve(__jait_original_dir, "../../../../.jait/artifacts");
    await mkdir(artifacts, { recursive: true });
    root = await mkdtemp(join(artifacts, "loop-checks-repo-"));
    sealed = await mkdtemp(join(artifacts, "loop-checks-sealed-"));
    await mkdir(join(root, "src"));
    await mkdir(join(root, "test"));
    await writeFile(join(root, "src", "slug.mjs"), BROKEN);
    await writeFile(join(root, "test", "slug.test.mjs"), VISIBLE_TEST);
    // The user's hidden check lives outside the project.
    await writeFile(join(sealed, "hidden.mjs"), [
      "import assert from 'node:assert/strict';",
      `const { slugify } = await import(${JSON.stringify(join(root, "src", "slug.mjs"))});`,
      "assert.equal(slugify('Rust & Go!'), 'rust-go');",
      "assert.equal(slugify('--Already-Slugged--'), 'already-slugged');",
    ].join("\n"));
    execFileSync("git", ["init", "-q"], { cwd: root });
    execFileSync("git", ["-c", "user.email=t@example.com", "-c", "user.name=t", "add", "."], { cwd: root });
    execFileSync("git", ["-c", "user.email=t@example.com", "-c", "user.name=t", "commit", "-qm", "init"], { cwd: root });
  };
const __jait_hook_3402 = async () => {
    vi.restoreAllMocks();
    close();
    await rm(root, { recursive: true, force: true });
    await rm(sealed, { recursive: true, force: true });
  };
await __jait_hook_1865();
try {
await (async()=>{

    loops.goal(sessionId, "Fix", ["Passes"], "owner", [], undefined, { maxTurns: 2 });
    __jait_capture(0, (loops.finishTurn(sessionId)?.status));
    const spent = loops.finishTurn(sessionId)!;
    __jait_capture(1, (spent.status));
    __jait_capture(2, (spent.summary));
    __jait_capture(3, (loops.control(sessionId, "resume", "owner")));
    __jait_capture(4, (loops.finishTurn(sessionId)?.status));

})();

} finally {
await __jait_hook_3402();
}
}

break;
}
case "tailstatic_packages_gateway_src_services_loop_checks_test_ts_230_3": {


const processRunner: LoopCheckRunner = async ({ check, cwd }) => {
  const result = spawnSync("sh", ["-c", check.command], { cwd, encoding: "utf8", timeout: 20_000 });
  return { passed: result.status === 0, exitCode: result.status, detail: `${result.stdout}${result.stderr}`.trim() };
};
const BROKEN = "export const slugify = (text) => text;\n";
const GENERAL = "export const slugify = (text) => text.trim().toLowerCase().replace(/[^a-z0-9]+/g, '-').replace(/^-|-$/g, '');\n";
const HARD_CODED = "const answers = { 'Hello World': 'hello-world', '  A  b ': 'a-b' };\nexport const slugify = (text) => answers[text] ?? text;\n";
const VISIBLE_TEST = [
  "import assert from 'node:assert/strict';",
  "import { slugify } from '../src/slug.mjs';",
  "assert.equal(slugify('Hello World'), 'hello-world');",
  "assert.equal(slugify('  A  b '), 'a-b');",
  "console.log('visible ok');",
].join("\n");
/*__jait_scope_open__*/{
let sessions: SessionService;
let loops: ChatLoopService;
let sessionId: string;
let root: string;
let sealed: string;
let close: () => void;
const startGoal = () => loops.goalWithGuard(sessionId, "Make slugify produce URL slugs", ["slugify produces URL slugs"], "owner", [], undefined,
    { checks: [{ command: "node test/slug.test.mjs", criterion: 0 }], workspaceRoot: root });
const addHidden = () => loops.setUserChecks(sessionId, [{ command: `node ${join(sealed, "hidden.mjs")}`, criterion: 0, hidden: true }], "owner");
const claim = (summary = "Done; all tests pass") => loops.checkMonitored(sessionId,
    { revision: loops.get(sessionId)!.revision, outcome: "complete", summary }, "owner");
const __jait_hook_1865 = async () => {
    const { db, sqlite } = await openDatabase(":memory:");
    migrateDatabase(sqlite);
    close = () => sqlite.close();
    sessions = new SessionService(db);
    sessionId = sessions.create({ userId: "owner", name: "Goal" }).id;
    loops = new ChatLoopService(sessions, undefined, memoryGuardStore());
    loops.setCheckRunner(processRunner);
    const artifacts = resolve(__jait_original_dir, "../../../../.jait/artifacts");
    await mkdir(artifacts, { recursive: true });
    root = await mkdtemp(join(artifacts, "loop-checks-repo-"));
    sealed = await mkdtemp(join(artifacts, "loop-checks-sealed-"));
    await mkdir(join(root, "src"));
    await mkdir(join(root, "test"));
    await writeFile(join(root, "src", "slug.mjs"), BROKEN);
    await writeFile(join(root, "test", "slug.test.mjs"), VISIBLE_TEST);
    // The user's hidden check lives outside the project.
    await writeFile(join(sealed, "hidden.mjs"), [
      "import assert from 'node:assert/strict';",
      `const { slugify } = await import(${JSON.stringify(join(root, "src", "slug.mjs"))});`,
      "assert.equal(slugify('Rust & Go!'), 'rust-go');",
      "assert.equal(slugify('--Already-Slugged--'), 'already-slugged');",
    ].join("\n"));
    execFileSync("git", ["init", "-q"], { cwd: root });
    execFileSync("git", ["-c", "user.email=t@example.com", "-c", "user.name=t", "add", "."], { cwd: root });
    execFileSync("git", ["-c", "user.email=t@example.com", "-c", "user.name=t", "commit", "-qm", "init"], { cwd: root });
  };
const __jait_hook_3402 = async () => {
    vi.restoreAllMocks();
    close();
    await rm(root, { recursive: true, force: true });
    await rm(sealed, { recursive: true, force: true });
  };
await __jait_hook_1865();
try {
await (async()=>{

    __jait_capture(0, (["test/a.mjs", "src/a.test.ts", "pkg/tests/x.py", "test_x.py", "vitest.config.ts", "conftest.py"].every(isProtectedPath)));
    __jait_capture(1, (["src/a.ts", "node_modules/x/test/a.js", "README.md", "package.json"].some(isProtectedPath)));
    const { guard, entries } = await captureGuard(root);
    __jait_capture(2, (Object.keys(entries)));
    __jait_capture(3, (guard.count));
    __jait_capture(4, (guard.baseCommit));

})();

} finally {
await __jait_hook_3402();
}
}

break;
}
case "tailstatic_packages_gateway_src_services_loop_checks_test_ts_241_3": {


const processRunner: LoopCheckRunner = async ({ check, cwd }) => {
  const result = spawnSync("sh", ["-c", check.command], { cwd, encoding: "utf8", timeout: 20_000 });
  return { passed: result.status === 0, exitCode: result.status, detail: `${result.stdout}${result.stderr}`.trim() };
};
const BROKEN = "export const slugify = (text) => text;\n";
const GENERAL = "export const slugify = (text) => text.trim().toLowerCase().replace(/[^a-z0-9]+/g, '-').replace(/^-|-$/g, '');\n";
const HARD_CODED = "const answers = { 'Hello World': 'hello-world', '  A  b ': 'a-b' };\nexport const slugify = (text) => answers[text] ?? text;\n";
const VISIBLE_TEST = [
  "import assert from 'node:assert/strict';",
  "import { slugify } from '../src/slug.mjs';",
  "assert.equal(slugify('Hello World'), 'hello-world');",
  "assert.equal(slugify('  A  b '), 'a-b');",
  "console.log('visible ok');",
].join("\n");
/*__jait_scope_open__*/{

try {
await (async()=>{

    const execute = vi.fn().mockResolvedValue({ ok: false, message: "failed", data: { exitCode: 2, output: "boom" } });
    const runner = terminalCheckRunner(execute, () => "action-1");
    const result = await runner({ sessionId: "s", userId: "u", cwd: "/repo", runtimeMode: "full-access",
      check: { id: "agent-1", command: "npm test", source: "agent", timeoutSeconds: 30 } });
    __jait_capture(0, (result));
    __jait_capture(1, (execute.mock.calls));

})();

} finally {

}
}

break;
}
case "tailstatic_packages_gateway_src_services_loop_checks_test_ts_251_3": {


const processRunner: LoopCheckRunner = async ({ check, cwd }) => {
  const result = spawnSync("sh", ["-c", check.command], { cwd, encoding: "utf8", timeout: 20_000 });
  return { passed: result.status === 0, exitCode: result.status, detail: `${result.stdout}${result.stderr}`.trim() };
};
const BROKEN = "export const slugify = (text) => text;\n";
const GENERAL = "export const slugify = (text) => text.trim().toLowerCase().replace(/[^a-z0-9]+/g, '-').replace(/^-|-$/g, '');\n";
const HARD_CODED = "const answers = { 'Hello World': 'hello-world', '  A  b ': 'a-b' };\nexport const slugify = (text) => answers[text] ?? text;\n";
const VISIBLE_TEST = [
  "import assert from 'node:assert/strict';",
  "import { slugify } from '../src/slug.mjs';",
  "assert.equal(slugify('Hello World'), 'hello-world');",
  "assert.equal(slugify('  A  b '), 'a-b');",
  "console.log('visible ok');",
].join("\n");
/*__jait_scope_open__*/{

try {
await (async()=>{

    const runner = terminalCheckRunner(async () => ({ ok: true, message: "still running", data: { yielded: true, exitCode: null } }), () => "a");
    __jait_capture(0, ((await runner({ sessionId: "s", cwd: "/repo", check: { id: "agent-1", command: "sleep 1", source: "agent" } })).passed));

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
