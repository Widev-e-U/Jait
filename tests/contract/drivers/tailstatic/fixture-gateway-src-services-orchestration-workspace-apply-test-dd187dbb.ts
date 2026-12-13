// Translated fixture from packages/gateway/src/services/orchestration/workspace-apply.test.ts; expected literals are in tail_static.rs.
import { execFileSync } from "node:child_process";
import { existsSync } from "node:fs";
import { mkdir, mkdtemp, readFile, rm, writeFile } from "node:fs/promises";
import { dirname, join, resolve } from "node:path";
import type { RepositoryService } from "../../../../packages/gateway/src/services/repositories.js";
import { integrationBranchName, taskBranchName, WorkflowWorkspaces, WorkspaceConflictError, WorkspaceError } from "../../../../packages/gateway/src/services/orchestration/workspace.js";
import { createRequire as __jait_createRequire } from 'node:module';
import { observe as __jait_observe } from '../tailtransport.ts';
import { mkdir as __jait_mkdir } from 'node:fs/promises';
import { fileURLToPath as __jait_fileURLToPath } from 'node:url';
const __jait_original_url=new URL("../../../../packages/gateway/src/services/orchestration/workspace-apply.test.ts",import.meta.url).href;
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
case "tailstatic_packages_gateway_src_services_orchestration_workspace_apply_test_ts_68_3": {


async function artifactsRoot(): Promise<string> {
  const root = resolve(__jait_original_dir, "../../../../../.jait/artifacts");
  await mkdir(root, { recursive: true });
  return root;
}
const GIT_ENV = {
  ...process.env,
  GIT_AUTHOR_NAME: "Workflow Test",
  GIT_AUTHOR_EMAIL: "workflow-test@example.invalid",
  GIT_COMMITTER_NAME: "Workflow Test",
  GIT_COMMITTER_EMAIL: "workflow-test@example.invalid",
};
function git(cwd: string, ...args: string[]): string {
  return execFileSync("git", args, { cwd, encoding: "utf8", env: GIT_ENV }).trim();
}
async function writeIn(root: string, relative: string, content: string): Promise<void> {
  await mkdir(dirname(join(root, relative)), { recursive: true });
  await writeFile(join(root, relative), content);
}
const USER = "owner-1";
const REPO_ID = "repo-1";
const RUN = "run-apply";
/*__jait_scope_open__*/{
let base: string;
let repo: string;
let workspaces: WorkflowWorkspaces;
const runRef = { userId: USER, repoId: REPO_ID, runId: RUN };
const ref = (taskId: string) => ({ ...runRef, taskId });
async function landTask(taskId: string, file: string, content: string): Promise<void> {
    const location = await workspaces.prepareWrite(ref(taskId), ["docs"]);
    await writeIn(location.path, file, content);
    await workspaces.integrate(ref(taskId), ["docs"], `workflow ${RUN}: ${taskId}`);
  }
const __jait_hook_1603 = async () => {
    base = await mkdtemp(join(await artifactsRoot(), "jait-wf-apply-"));
    repo = join(base, "repo");
    await mkdir(repo);
    git(repo, "init", "-q", "-b", "main");
    git(repo, "config", "user.email", "workflow-test@example.invalid");
    git(repo, "config", "user.name", "Workflow Test");
    await writeIn(repo, "README.md", "base\n");
    git(repo, "add", "README.md");
    git(repo, "commit", "-q", "-m", "base");
    const owned = { id: REPO_ID, userId: USER, localPath: repo, deviceId: null };
    const repositories = { getById: (id: string) => (id === REPO_ID ? owned : undefined) } as unknown as Pick<RepositoryService, "getById">;
    workspaces = new WorkflowWorkspaces({ root: join(base, "worktrees"), repositories });
  };
const __jait_hook_2375 = async () => {
    await rm(base, { recursive: true, force: true });
  };
await __jait_hook_1603();
try {
await (async()=>{

    const before = await workspaces.integrationStatus(runRef);
    __jait_capture(0, (before));

    await landTask("A", "docs/a.md", "a\n");
    const status = await workspaces.integrationStatus(runRef);
    __jait_capture(1, (status), ({ exists: true, branch: integrationBranchName(RUN), targetBranch: "main", applied: false, commitsAhead: 2 }));
    __jait_capture(2, (status.changedFiles));
    __jait_capture(3, (status.worktrees));

    const applied = await workspaces.apply(runRef);
    __jait_capture(4, (applied));
    __jait_capture(5, (await readFile(join(repo, "docs/a.md"), "utf8")));
    __jait_capture(6, (git(repo, "branch", "--show-current")));
    await __jait_captureResolved(7, (workspaces.integrationStatus(runRef)));
    // Applying again changes nothing.
    await __jait_captureResolved(8, (workspaces.apply(runRef)));
  
})();

} finally {
await __jait_hook_2375();
}
}

break;
}
case "tailstatic_packages_gateway_src_services_orchestration_workspace_apply_test_ts_87_3": {


async function artifactsRoot(): Promise<string> {
  const root = resolve(__jait_original_dir, "../../../../../.jait/artifacts");
  await mkdir(root, { recursive: true });
  return root;
}
const GIT_ENV = {
  ...process.env,
  GIT_AUTHOR_NAME: "Workflow Test",
  GIT_AUTHOR_EMAIL: "workflow-test@example.invalid",
  GIT_COMMITTER_NAME: "Workflow Test",
  GIT_COMMITTER_EMAIL: "workflow-test@example.invalid",
};
function git(cwd: string, ...args: string[]): string {
  return execFileSync("git", args, { cwd, encoding: "utf8", env: GIT_ENV }).trim();
}
async function writeIn(root: string, relative: string, content: string): Promise<void> {
  await mkdir(dirname(join(root, relative)), { recursive: true });
  await writeFile(join(root, relative), content);
}
const USER = "owner-1";
const REPO_ID = "repo-1";
const RUN = "run-apply";
/*__jait_scope_open__*/{
let base: string;
let repo: string;
let workspaces: WorkflowWorkspaces;
const runRef = { userId: USER, repoId: REPO_ID, runId: RUN };
const ref = (taskId: string) => ({ ...runRef, taskId });
async function landTask(taskId: string, file: string, content: string): Promise<void> {
    const location = await workspaces.prepareWrite(ref(taskId), ["docs"]);
    await writeIn(location.path, file, content);
    await workspaces.integrate(ref(taskId), ["docs"], `workflow ${RUN}: ${taskId}`);
  }
const __jait_hook_1603 = async () => {
    base = await mkdtemp(join(await artifactsRoot(), "jait-wf-apply-"));
    repo = join(base, "repo");
    await mkdir(repo);
    git(repo, "init", "-q", "-b", "main");
    git(repo, "config", "user.email", "workflow-test@example.invalid");
    git(repo, "config", "user.name", "Workflow Test");
    await writeIn(repo, "README.md", "base\n");
    git(repo, "add", "README.md");
    git(repo, "commit", "-q", "-m", "base");
    const owned = { id: REPO_ID, userId: USER, localPath: repo, deviceId: null };
    const repositories = { getById: (id: string) => (id === REPO_ID ? owned : undefined) } as unknown as Pick<RepositoryService, "getById">;
    workspaces = new WorkflowWorkspaces({ root: join(base, "worktrees"), repositories });
  };
const __jait_hook_2375 = async () => {
    await rm(base, { recursive: true, force: true });
  };
await __jait_hook_1603();
try {
await (async()=>{

    await landTask("A", "docs/a.md", "from the run\n");
    await writeIn(repo, "README.md", "local edit\n");
    await __jait_rejected(0, workspaces.apply(runRef), (WorkspaceError));
    git(repo, "checkout", "-q", "README.md");

    git(repo, "checkout", "-q", "--detach");
    await __jait_rejected(1, workspaces.apply(runRef));
    git(repo, "checkout", "-q", "main");

    await writeIn(repo, "docs/a.md", "from the owner\n");
    git(repo, "add", "docs/a.md");
    git(repo, "commit", "-q", "-m", "owner change");
    const head = git(repo, "rev-parse", "HEAD");
    await __jait_rejected(2, workspaces.apply(runRef), (WorkspaceConflictError));
    __jait_capture(3, (git(repo, "rev-parse", "HEAD")), (head));
    __jait_capture(4, (git(repo, "status", "--porcelain")));
    __jait_capture(5, (await readFile(join(repo, "docs/a.md"), "utf8")));
  
})();

} finally {
await __jait_hook_2375();
}
}

break;
}
case "tailstatic_packages_gateway_src_services_orchestration_workspace_apply_test_ts_107_3": {


async function artifactsRoot(): Promise<string> {
  const root = resolve(__jait_original_dir, "../../../../../.jait/artifacts");
  await mkdir(root, { recursive: true });
  return root;
}
const GIT_ENV = {
  ...process.env,
  GIT_AUTHOR_NAME: "Workflow Test",
  GIT_AUTHOR_EMAIL: "workflow-test@example.invalid",
  GIT_COMMITTER_NAME: "Workflow Test",
  GIT_COMMITTER_EMAIL: "workflow-test@example.invalid",
};
function git(cwd: string, ...args: string[]): string {
  return execFileSync("git", args, { cwd, encoding: "utf8", env: GIT_ENV }).trim();
}
async function writeIn(root: string, relative: string, content: string): Promise<void> {
  await mkdir(dirname(join(root, relative)), { recursive: true });
  await writeFile(join(root, relative), content);
}
const USER = "owner-1";
const REPO_ID = "repo-1";
const RUN = "run-apply";
/*__jait_scope_open__*/{
let base: string;
let repo: string;
let workspaces: WorkflowWorkspaces;
const runRef = { userId: USER, repoId: REPO_ID, runId: RUN };
const ref = (taskId: string) => ({ ...runRef, taskId });
async function landTask(taskId: string, file: string, content: string): Promise<void> {
    const location = await workspaces.prepareWrite(ref(taskId), ["docs"]);
    await writeIn(location.path, file, content);
    await workspaces.integrate(ref(taskId), ["docs"], `workflow ${RUN}: ${taskId}`);
  }
const __jait_hook_1603 = async () => {
    base = await mkdtemp(join(await artifactsRoot(), "jait-wf-apply-"));
    repo = join(base, "repo");
    await mkdir(repo);
    git(repo, "init", "-q", "-b", "main");
    git(repo, "config", "user.email", "workflow-test@example.invalid");
    git(repo, "config", "user.name", "Workflow Test");
    await writeIn(repo, "README.md", "base\n");
    git(repo, "add", "README.md");
    git(repo, "commit", "-q", "-m", "base");
    const owned = { id: REPO_ID, userId: USER, localPath: repo, deviceId: null };
    const repositories = { getById: (id: string) => (id === REPO_ID ? owned : undefined) } as unknown as Pick<RepositoryService, "getById">;
    workspaces = new WorkflowWorkspaces({ root: join(base, "worktrees"), repositories });
  };
const __jait_hook_2375 = async () => {
    await rm(base, { recursive: true, force: true });
  };
await __jait_hook_1603();
try {
await (async()=>{

    await landTask("A", "docs/a.md", "a\n");
    const dirty = await workspaces.prepareWrite(ref("B"), ["docs"]);
    await writeIn(dirty.path, "docs/b.md", "unfinished\n");

    const first = await workspaces.cleanup(runRef, { deleteMergedBranches: true });
    __jait_capture(0, (first.kept), ([dirty.path]));
    __jait_capture(1, (first.removed));
    __jait_capture(2, (existsSync(workspaces.taskPath(RUN, "A"))));
    __jait_capture(3, (existsSync(dirty.path)));
    // A's work is in the review branch, so its branch goes. B is checked out and unmerged, and
    // the review branch is not applied yet, so both stay.
    __jait_capture(4, (first.deletedBranches), ([taskBranchName(RUN, "A")]));
    __jait_capture(5, (git(repo, "branch", "--list", integrationBranchName(RUN))));
    __jait_capture(6, (git(repo, "branch", "--list", taskBranchName(RUN, "B"))));

    await workspaces.apply(runRef);
    const second = await workspaces.cleanup(runRef, { deleteMergedBranches: true });
    __jait_capture(7, (second.deletedBranches), ([integrationBranchName(RUN)]));
    __jait_capture(8, (second.kept), ([dirty.path]));
  
})();

} finally {
await __jait_hook_2375();
}
}

break;
}
default: throw new Error('unknown tailstatic fixture');
 }
 return __jait_observations;
}
