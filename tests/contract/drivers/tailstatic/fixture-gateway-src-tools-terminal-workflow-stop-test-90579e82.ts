// Translated fixture from packages/gateway/src/tools/terminal-workflow-stop.test.ts; expected literals are in tail_static.rs.
import type { SurfaceRegistry } from "../../../../packages/gateway/src/surfaces/registry.js";
import { createJaitTerminalTool, executeInTerminal, type WorkflowCommandStop } from "../../../../packages/gateway/src/tools/terminal-tools.js";
import { createRequire as __jait_createRequire } from 'node:module';
import { observe as __jait_observe } from '../tailtransport.ts';
import { mkdir as __jait_mkdir } from 'node:fs/promises';
import { fileURLToPath as __jait_fileURLToPath } from 'node:url';
const __jait_original_url=new URL("../../../../packages/gateway/src/tools/terminal-workflow-stop.test.ts",import.meta.url).href;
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
case "tailstatic_packages_gateway_src_tools_terminal_workflow_stop_test_ts_40_3": {


type Surface = Parameters<typeof executeInTerminal>[0];
function makeTerminal() {
  const exitListeners = new Set<(exitCode: number | null) => void>();
  const outputListeners = new Set<(data: string) => void>();
  const writes: string[] = [];
  let exited = false;
  return {
    writes,
    surface: {
      write(data: string) { writes.push(data); },
      snapshot() { return { metadata: { shell: "bash" } }; },
      addOutputListener(listener: (data: string) => void) { outputListeners.add(listener); },
      removeOutputListener(listener: (data: string) => void) { outputListeners.delete(listener); },
      addExitListener(listener: (exitCode: number | null) => void) { exitListeners.add(listener); },
      removeExitListener(listener: (exitCode: number | null) => void) { exitListeners.delete(listener); },
    } as unknown as Surface,
    emit(data: string) {
      for (const listener of outputListeners) listener(data);
    },
    exit(exitCode: number) {
      if (exited) return;
      exited = true;
      for (const listener of exitListeners) listener(exitCode);
    },
  };
}
const tick = (ms: number) => new Promise<void>((resolve) => setTimeout(resolve, ms));
/*__jait_scope_open__*/{

try {
await (async()=>{

    const terminal = makeTerminal();
    const controller = new AbortController();
    const outcome: { result?: { exitCode: number | null; timedOut: boolean } } = {};
    let hardStops = 0;
    const workflowStop: WorkflowCommandStop = {
      graceMs: 20,
      hardStop: async () => {
        hardStops += 1;
        terminal.exit(137);
        return true;
      },
    };
    const running = executeInTerminal(
      terminal.surface, "sleep 60", 60_000, "bash", "/tmp", undefined, controller.signal, undefined, undefined, workflowStop,
    ).then((result) => { outcome.result = result; });

    await tick(5);
    controller.abort();
    await tick(5);
    __jait_capture(0, (terminal.writes));
    __jait_captureType(1, (outcome.result));

    await running;
    __jait_capture(2, (hardStops));
    __jait_capture(3, (outcome.result));
  
})();

} finally {

}
}

break;
}
case "tailstatic_packages_gateway_src_tools_terminal_workflow_stop_test_ts_68_3": {


type Surface = Parameters<typeof executeInTerminal>[0];
function makeTerminal() {
  const exitListeners = new Set<(exitCode: number | null) => void>();
  const outputListeners = new Set<(data: string) => void>();
  const writes: string[] = [];
  let exited = false;
  return {
    writes,
    surface: {
      write(data: string) { writes.push(data); },
      snapshot() { return { metadata: { shell: "bash" } }; },
      addOutputListener(listener: (data: string) => void) { outputListeners.add(listener); },
      removeOutputListener(listener: (data: string) => void) { outputListeners.delete(listener); },
      addExitListener(listener: (exitCode: number | null) => void) { exitListeners.add(listener); },
      removeExitListener(listener: (exitCode: number | null) => void) { exitListeners.delete(listener); },
    } as unknown as Surface,
    emit(data: string) {
      for (const listener of outputListeners) listener(data);
    },
    exit(exitCode: number) {
      if (exited) return;
      exited = true;
      for (const listener of exitListeners) listener(exitCode);
    },
  };
}
const tick = (ms: number) => new Promise<void>((resolve) => setTimeout(resolve, ms));
/*__jait_scope_open__*/{

try {
await (async()=>{

    const terminal = makeTerminal();
    const outcome = await executeInTerminal(
      terminal.surface, "sleep 60", 30, "bash", "/tmp", undefined, undefined, undefined, undefined,
      { graceMs: 10, hardStop: async () => { terminal.exit(137); return true; } },
    );
    __jait_capture(0, (outcome));
    __jait_capture(1, (terminal.writes));
  
})();

} finally {

}
}

break;
}
case "tailstatic_packages_gateway_src_tools_terminal_workflow_stop_test_ts_78_3": {


type Surface = Parameters<typeof executeInTerminal>[0];
function makeTerminal() {
  const exitListeners = new Set<(exitCode: number | null) => void>();
  const outputListeners = new Set<(data: string) => void>();
  const writes: string[] = [];
  let exited = false;
  return {
    writes,
    surface: {
      write(data: string) { writes.push(data); },
      snapshot() { return { metadata: { shell: "bash" } }; },
      addOutputListener(listener: (data: string) => void) { outputListeners.add(listener); },
      removeOutputListener(listener: (data: string) => void) { outputListeners.delete(listener); },
      addExitListener(listener: (exitCode: number | null) => void) { exitListeners.add(listener); },
      removeExitListener(listener: (exitCode: number | null) => void) { exitListeners.delete(listener); },
    } as unknown as Surface,
    emit(data: string) {
      for (const listener of outputListeners) listener(data);
    },
    exit(exitCode: number) {
      if (exited) return;
      exited = true;
      for (const listener of exitListeners) listener(exitCode);
    },
  };
}
const tick = (ms: number) => new Promise<void>((resolve) => setTimeout(resolve, ms));
/*__jait_scope_open__*/{

try {
await (async()=>{

    const terminal = makeTerminal();
    const controller = new AbortController();
    const outcome: { result?: { exitCode: number | null } } = {};
    const running = executeInTerminal(
      terminal.surface, "sleep 60", 60_000, "bash", "/tmp", undefined, controller.signal, undefined, undefined,
      { graceMs: 20, hardStop: async () => { terminal.exit(137); return true; } },
    ).then((result) => { outcome.result = result; });

    terminal.emit("user@host:/tmp$ ");
    await tick(150);
    __jait_captureType(0, (outcome.result));

    controller.abort();
    await running;
    __jait_capture(1, (outcome.result));
  
})();

} finally {

}
}

break;
}
case "tailstatic_packages_gateway_src_tools_terminal_workflow_stop_test_ts_96_3": {


type Surface = Parameters<typeof executeInTerminal>[0];
function makeTerminal() {
  const exitListeners = new Set<(exitCode: number | null) => void>();
  const outputListeners = new Set<(data: string) => void>();
  const writes: string[] = [];
  let exited = false;
  return {
    writes,
    surface: {
      write(data: string) { writes.push(data); },
      snapshot() { return { metadata: { shell: "bash" } }; },
      addOutputListener(listener: (data: string) => void) { outputListeners.add(listener); },
      removeOutputListener(listener: (data: string) => void) { outputListeners.delete(listener); },
      addExitListener(listener: (exitCode: number | null) => void) { exitListeners.add(listener); },
      removeExitListener(listener: (exitCode: number | null) => void) { exitListeners.delete(listener); },
    } as unknown as Surface,
    emit(data: string) {
      for (const listener of outputListeners) listener(data);
    },
    exit(exitCode: number) {
      if (exited) return;
      exited = true;
      for (const listener of exitListeners) listener(exitCode);
    },
  };
}
const tick = (ms: number) => new Promise<void>((resolve) => setTimeout(resolve, ms));
/*__jait_scope_open__*/{

try {
await (async()=>{

    const terminal = makeTerminal();
    const controller = new AbortController();
    const running = executeInTerminal(
      terminal.surface, "sleep 60", 60_000, "bash", "/tmp", undefined, controller.signal, undefined, undefined,
      { graceMs: 5, hardStop: async () => false },
    );
    controller.abort();
    await __jait_captureResolved(0, (running));
  
})();

} finally {

}
}

break;
}
case "tailstatic_packages_gateway_src_tools_terminal_workflow_stop_test_ts_107_3": {


type Surface = Parameters<typeof executeInTerminal>[0];
function makeTerminal() {
  const exitListeners = new Set<(exitCode: number | null) => void>();
  const outputListeners = new Set<(data: string) => void>();
  const writes: string[] = [];
  let exited = false;
  return {
    writes,
    surface: {
      write(data: string) { writes.push(data); },
      snapshot() { return { metadata: { shell: "bash" } }; },
      addOutputListener(listener: (data: string) => void) { outputListeners.add(listener); },
      removeOutputListener(listener: (data: string) => void) { outputListeners.delete(listener); },
      addExitListener(listener: (exitCode: number | null) => void) { exitListeners.add(listener); },
      removeExitListener(listener: (exitCode: number | null) => void) { exitListeners.delete(listener); },
    } as unknown as Surface,
    emit(data: string) {
      for (const listener of outputListeners) listener(data);
    },
    exit(exitCode: number) {
      if (exited) return;
      exited = true;
      for (const listener of exitListeners) listener(exitCode);
    },
  };
}
const tick = (ms: number) => new Promise<void>((resolve) => setTimeout(resolve, ms));
/*__jait_scope_open__*/{

try {
await (async()=>{

    // Gateway shutdown tearing the terminal down mid-command must not read as a passing gate.
    const terminal = makeTerminal();
    const running = executeInTerminal(
      terminal.surface, "sleep 45", 60_000, "bash", "/tmp", undefined, undefined, undefined, undefined,
      { graceMs: 20, hardStop: async () => { terminal.exit(0); return true; } },
    );
    await tick(5);
    terminal.exit(0);
    await __jait_captureResolved(0, (running));
  
})();

} finally {

}
}

break;
}
case "tailstatic_packages_gateway_src_tools_terminal_workflow_stop_test_ts_119_3": {


type Surface = Parameters<typeof executeInTerminal>[0];
function makeTerminal() {
  const exitListeners = new Set<(exitCode: number | null) => void>();
  const outputListeners = new Set<(data: string) => void>();
  const writes: string[] = [];
  let exited = false;
  return {
    writes,
    surface: {
      write(data: string) { writes.push(data); },
      snapshot() { return { metadata: { shell: "bash" } }; },
      addOutputListener(listener: (data: string) => void) { outputListeners.add(listener); },
      removeOutputListener(listener: (data: string) => void) { outputListeners.delete(listener); },
      addExitListener(listener: (exitCode: number | null) => void) { exitListeners.add(listener); },
      removeExitListener(listener: (exitCode: number | null) => void) { exitListeners.delete(listener); },
    } as unknown as Surface,
    emit(data: string) {
      for (const listener of outputListeners) listener(data);
    },
    exit(exitCode: number) {
      if (exited) return;
      exited = true;
      for (const listener of exitListeners) listener(exitCode);
    },
  };
}
const tick = (ms: number) => new Promise<void>((resolve) => setTimeout(resolve, ms));
/*__jait_scope_open__*/{

try {
await (async()=>{

    const terminal = makeTerminal();
    const running = executeInTerminal(
      terminal.surface, "true", 60_000, "bash", "/tmp", undefined, undefined, undefined, undefined,
      { graceMs: 20, hardStop: async () => { terminal.exit(0); return true; } },
    );
    await tick(5);
    terminal.emit("\x1b]633;D;0\x07");
    terminal.exit(0);
    await __jait_captureResolved(0, (running));
  
})();

} finally {

}
}

break;
}
case "tailstatic_packages_gateway_src_tools_terminal_workflow_stop_test_ts_131_3": {


type Surface = Parameters<typeof executeInTerminal>[0];
function makeTerminal() {
  const exitListeners = new Set<(exitCode: number | null) => void>();
  const outputListeners = new Set<(data: string) => void>();
  const writes: string[] = [];
  let exited = false;
  return {
    writes,
    surface: {
      write(data: string) { writes.push(data); },
      snapshot() { return { metadata: { shell: "bash" } }; },
      addOutputListener(listener: (data: string) => void) { outputListeners.add(listener); },
      removeOutputListener(listener: (data: string) => void) { outputListeners.delete(listener); },
      addExitListener(listener: (exitCode: number | null) => void) { exitListeners.add(listener); },
      removeExitListener(listener: (exitCode: number | null) => void) { exitListeners.delete(listener); },
    } as unknown as Surface,
    emit(data: string) {
      for (const listener of outputListeners) listener(data);
    },
    exit(exitCode: number) {
      if (exited) return;
      exited = true;
      for (const listener of exitListeners) listener(exitCode);
    },
  };
}
const tick = (ms: number) => new Promise<void>((resolve) => setTimeout(resolve, ms));
/*__jait_scope_open__*/{

try {
await (async()=>{

    const terminal = makeTerminal();
    const running = executeInTerminal(terminal.surface, "exit 0", 60_000, "bash", "/tmp");
    await tick(5);
    terminal.exit(0);
    await __jait_captureResolved(0, (running));
  
})();

} finally {

}
}

break;
}
case "tailstatic_packages_gateway_src_tools_terminal_workflow_stop_test_ts_139_3": {


type Surface = Parameters<typeof executeInTerminal>[0];
function makeTerminal() {
  const exitListeners = new Set<(exitCode: number | null) => void>();
  const outputListeners = new Set<(data: string) => void>();
  const writes: string[] = [];
  let exited = false;
  return {
    writes,
    surface: {
      write(data: string) { writes.push(data); },
      snapshot() { return { metadata: { shell: "bash" } }; },
      addOutputListener(listener: (data: string) => void) { outputListeners.add(listener); },
      removeOutputListener(listener: (data: string) => void) { outputListeners.delete(listener); },
      addExitListener(listener: (exitCode: number | null) => void) { exitListeners.add(listener); },
      removeExitListener(listener: (exitCode: number | null) => void) { exitListeners.delete(listener); },
    } as unknown as Surface,
    emit(data: string) {
      for (const listener of outputListeners) listener(data);
    },
    exit(exitCode: number) {
      if (exited) return;
      exited = true;
      for (const listener of exitListeners) listener(exitCode);
    },
  };
}
const tick = (ms: number) => new Promise<void>((resolve) => setTimeout(resolve, ms));
/*__jait_scope_open__*/{

try {
await (async()=>{

    const terminal = makeTerminal();
    const controller = new AbortController();
    const running = executeInTerminal(terminal.surface, "sleep 60", 60_000, "bash", "/tmp", undefined, controller.signal);
    controller.abort();
    await __jait_captureResolved(0, (running));
    __jait_capture(1, (terminal.writes));
  
})();

} finally {

}
}

break;
}
case "tailstatic_packages_gateway_src_tools_terminal_workflow_stop_test_ts_150_3_each0": {


type Surface = Parameters<typeof executeInTerminal>[0];
function makeTerminal() {
  const exitListeners = new Set<(exitCode: number | null) => void>();
  const outputListeners = new Set<(data: string) => void>();
  const writes: string[] = [];
  let exited = false;
  return {
    writes,
    surface: {
      write(data: string) { writes.push(data); },
      snapshot() { return { metadata: { shell: "bash" } }; },
      addOutputListener(listener: (data: string) => void) { outputListeners.add(listener); },
      removeOutputListener(listener: (data: string) => void) { outputListeners.delete(listener); },
      addExitListener(listener: (exitCode: number | null) => void) { exitListeners.add(listener); },
      removeExitListener(listener: (exitCode: number | null) => void) { exitListeners.delete(listener); },
    } as unknown as Surface,
    emit(data: string) {
      for (const listener of outputListeners) listener(data);
    },
    exit(exitCode: number) {
      if (exited) return;
      exited = true;
      for (const listener of exitListeners) listener(exitCode);
    },
  };
}
const tick = (ms: number) => new Promise<void>((resolve) => setTimeout(resolve, ms));
/*__jait_scope_open__*/{
/*__jait_scope_open__*/{
const exitCode = 0;

try {
await (async()=>{

    const terminal = makeTerminal();
    const terminalId = "terminal-result-test";
    const surface = Object.assign(terminal.surface, {
      type: "terminal",
      state: "running",
      touch() {},
      write() {
        queueMicrotask(() => {
          terminal.emit("connection refused\n");
          terminal.exit(exitCode);
        });
      },
    });
    const registry = { getSurface: () => surface } as unknown as SurfaceRegistry;
    const result = await createJaitTerminalTool(registry).execute(
      { command: "printf 'connection refused\\n'", terminalId },
      { sessionId: "terminal-result-test", actionId: `exit-${exitCode}`, requestedBy: "user", projectRoot: process.cwd() },
    );
    __jait_capture(0, (result), ({ ok: exitCode === 0, data: { exitCode, output: "connection refused" } }));
  
})();

} finally {

}
}
}

break;
}
case "tailstatic_packages_gateway_src_tools_terminal_workflow_stop_test_ts_150_3_each1": {


type Surface = Parameters<typeof executeInTerminal>[0];
function makeTerminal() {
  const exitListeners = new Set<(exitCode: number | null) => void>();
  const outputListeners = new Set<(data: string) => void>();
  const writes: string[] = [];
  let exited = false;
  return {
    writes,
    surface: {
      write(data: string) { writes.push(data); },
      snapshot() { return { metadata: { shell: "bash" } }; },
      addOutputListener(listener: (data: string) => void) { outputListeners.add(listener); },
      removeOutputListener(listener: (data: string) => void) { outputListeners.delete(listener); },
      addExitListener(listener: (exitCode: number | null) => void) { exitListeners.add(listener); },
      removeExitListener(listener: (exitCode: number | null) => void) { exitListeners.delete(listener); },
    } as unknown as Surface,
    emit(data: string) {
      for (const listener of outputListeners) listener(data);
    },
    exit(exitCode: number) {
      if (exited) return;
      exited = true;
      for (const listener of exitListeners) listener(exitCode);
    },
  };
}
const tick = (ms: number) => new Promise<void>((resolve) => setTimeout(resolve, ms));
/*__jait_scope_open__*/{
/*__jait_scope_open__*/{
const exitCode = 1;

try {
await (async()=>{

    const terminal = makeTerminal();
    const terminalId = "terminal-result-test";
    const surface = Object.assign(terminal.surface, {
      type: "terminal",
      state: "running",
      touch() {},
      write() {
        queueMicrotask(() => {
          terminal.emit("connection refused\n");
          terminal.exit(exitCode);
        });
      },
    });
    const registry = { getSurface: () => surface } as unknown as SurfaceRegistry;
    const result = await createJaitTerminalTool(registry).execute(
      { command: "printf 'connection refused\\n'", terminalId },
      { sessionId: "terminal-result-test", actionId: `exit-${exitCode}`, requestedBy: "user", projectRoot: process.cwd() },
    );
    __jait_capture(0, (result), ({ ok: exitCode === 0, data: { exitCode, output: "connection refused" } }));
  
})();

} finally {

}
}
}

break;
}
default: throw new Error('unknown tailstatic fixture');
 }
 return __jait_observations;
}
