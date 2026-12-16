// Translated fixture from packages/gateway/src/services/thread-defaults.test.ts; expected literals are in tail_static.rs.
import { normalizeReasoningEffort, resolveChatSelection, resolveThreadSelectionDefaults } from "../../../../packages/gateway/src/services/thread-defaults.js";
import type { SessionStateService } from "../../../../packages/gateway/src/services/session-state.js";
import type { UserService, UserSettingsRecord } from "../../../../packages/gateway/src/services/users.js";
import { vi } from '../tailmock.ts';
import { createRequire as __jait_createRequire } from 'node:module';
import { observe as __jait_observe } from '../tailtransport.ts';
import { mkdir as __jait_mkdir } from 'node:fs/promises';
import { fileURLToPath as __jait_fileURLToPath } from 'node:url';
const __jait_original_url=new URL("../../../../packages/gateway/src/services/thread-defaults.test.ts",import.meta.url).href;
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
case "tailstatic_packages_gateway_src_services_thread_defaults_test_ts_45_3": {


function makeUserService(chatProvider: UserSettingsRecord["chatProvider"]): UserService {
  return {
    getSettings: vi.fn((_userId: string): UserSettingsRecord => ({
      userId: _userId,
      theme: "system",
      apiKeys: {},
      disabledTools: [],
      sttProvider: "whisper",
      chatProvider,
      jaitBackend: "openai",
      recentModels: [],
      workspacePickerPath: null,
      workspacePickerNodeId: null,
      updatedAt: new Date().toISOString(),
    })),
  } as unknown as UserService;
}
function makeSessionState(state: Record<string, unknown>): SessionStateService {
  return {
    get: (_sessionId: string, keys?: string[]) => {
      if (!keys?.length) return { ...state };
      const out: Record<string, unknown> = {};
      for (const key of keys) {
        if (key in state) out[key] = state[key];
      }
      return out;
    },
  } as unknown as SessionStateService;
}
/*__jait_scope_open__*/{

try {
await (async()=>{

    __jait_capture(0, (resolveThreadSelectionDefaults({})));
  
})();

} finally {

}
}

break;
}
case "tailstatic_packages_gateway_src_services_thread_defaults_test_ts_49_3": {


function makeUserService(chatProvider: UserSettingsRecord["chatProvider"]): UserService {
  return {
    getSettings: vi.fn((_userId: string): UserSettingsRecord => ({
      userId: _userId,
      theme: "system",
      apiKeys: {},
      disabledTools: [],
      sttProvider: "whisper",
      chatProvider,
      jaitBackend: "openai",
      recentModels: [],
      workspacePickerPath: null,
      workspacePickerNodeId: null,
      updatedAt: new Date().toISOString(),
    })),
  } as unknown as UserService;
}
function makeSessionState(state: Record<string, unknown>): SessionStateService {
  return {
    get: (_sessionId: string, keys?: string[]) => {
      if (!keys?.length) return { ...state };
      const out: Record<string, unknown> = {};
      for (const key of keys) {
        if (key in state) out[key] = state[key];
      }
      return out;
    },
  } as unknown as SessionStateService;
}
/*__jait_scope_open__*/{

try {
await (async()=>{

    const userService = makeUserService("claude-code");
    const result = resolveThreadSelectionDefaults({
      userId: "user-1",
      sessionId: "session-1",
      userService,
      sessionState: makeSessionState({}),
    });

    __jait_capture(0, (result));
    __jait_capture(1, (userService.getSettings.mock.calls));
  
})();

} finally {

}
}

break;
}
case "tailstatic_packages_gateway_src_services_thread_defaults_test_ts_67_3": {


function makeUserService(chatProvider: UserSettingsRecord["chatProvider"]): UserService {
  return {
    getSettings: vi.fn((_userId: string): UserSettingsRecord => ({
      userId: _userId,
      theme: "system",
      apiKeys: {},
      disabledTools: [],
      sttProvider: "whisper",
      chatProvider,
      jaitBackend: "openai",
      recentModels: [],
      workspacePickerPath: null,
      workspacePickerNodeId: null,
      updatedAt: new Date().toISOString(),
    })),
  } as unknown as UserService;
}
function makeSessionState(state: Record<string, unknown>): SessionStateService {
  return {
    get: (_sessionId: string, keys?: string[]) => {
      if (!keys?.length) return { ...state };
      const out: Record<string, unknown> = {};
      for (const key of keys) {
        if (key in state) out[key] = state[key];
      }
      return out;
    },
  } as unknown as SessionStateService;
}
/*__jait_scope_open__*/{

try {
await (async()=>{

    const userService = makeUserService("codex");
    const result = resolveThreadSelectionDefaults({ userId: "user-1", userService });

    __jait_captureType(0, (result.providerId));
    __jait_captureType(1, (result.model));
    __jait_capture(2, (userService.getSettings.mock.calls));
  
})();

} finally {

}
}

break;
}
case "tailstatic_packages_gateway_src_services_thread_defaults_test_ts_76_3": {


function makeUserService(chatProvider: UserSettingsRecord["chatProvider"]): UserService {
  return {
    getSettings: vi.fn((_userId: string): UserSettingsRecord => ({
      userId: _userId,
      theme: "system",
      apiKeys: {},
      disabledTools: [],
      sttProvider: "whisper",
      chatProvider,
      jaitBackend: "openai",
      recentModels: [],
      workspacePickerPath: null,
      workspacePickerNodeId: null,
      updatedAt: new Date().toISOString(),
    })),
  } as unknown as UserService;
}
function makeSessionState(state: Record<string, unknown>): SessionStateService {
  return {
    get: (_sessionId: string, keys?: string[]) => {
      if (!keys?.length) return { ...state };
      const out: Record<string, unknown> = {};
      for (const key of keys) {
        if (key in state) out[key] = state[key];
      }
      return out;
    },
  } as unknown as SessionStateService;
}
/*__jait_scope_open__*/{

try {
await (async()=>{

    const result = resolveThreadSelectionDefaults({
      userId: "user-1",
      sessionId: "session-1",
      userService: makeUserService("claude-code"),
      sessionState: makeSessionState({ "chat.provider": "codex" }),
    });

    __jait_capture(0, (result.providerId));
  
})();

} finally {

}
}

break;
}
case "tailstatic_packages_gateway_src_services_thread_defaults_test_ts_87_3": {


function makeUserService(chatProvider: UserSettingsRecord["chatProvider"]): UserService {
  return {
    getSettings: vi.fn((_userId: string): UserSettingsRecord => ({
      userId: _userId,
      theme: "system",
      apiKeys: {},
      disabledTools: [],
      sttProvider: "whisper",
      chatProvider,
      jaitBackend: "openai",
      recentModels: [],
      workspacePickerPath: null,
      workspacePickerNodeId: null,
      updatedAt: new Date().toISOString(),
    })),
  } as unknown as UserService;
}
function makeSessionState(state: Record<string, unknown>): SessionStateService {
  return {
    get: (_sessionId: string, keys?: string[]) => {
      if (!keys?.length) return { ...state };
      const out: Record<string, unknown> = {};
      for (const key of keys) {
        if (key in state) out[key] = state[key];
      }
      return out;
    },
  } as unknown as SessionStateService;
}
/*__jait_scope_open__*/{

try {
await (async()=>{

    __jait_capture(0, (resolveThreadSelectionDefaults({
      sessionId: "session-1",
      sessionState: makeSessionState({ "chat.provider": "  codex  " }),
    }).providerId));

    __jait_captureType(1, (resolveThreadSelectionDefaults({
      sessionId: "session-1",
      sessionState: makeSessionState({ "chat.provider": "   " }),
    }).providerId));
  
})();

} finally {

}
}

break;
}
case "tailstatic_packages_gateway_src_services_thread_defaults_test_ts_99_3": {


function makeUserService(chatProvider: UserSettingsRecord["chatProvider"]): UserService {
  return {
    getSettings: vi.fn((_userId: string): UserSettingsRecord => ({
      userId: _userId,
      theme: "system",
      apiKeys: {},
      disabledTools: [],
      sttProvider: "whisper",
      chatProvider,
      jaitBackend: "openai",
      recentModels: [],
      workspacePickerPath: null,
      workspacePickerNodeId: null,
      updatedAt: new Date().toISOString(),
    })),
  } as unknown as UserService;
}
function makeSessionState(state: Record<string, unknown>): SessionStateService {
  return {
    get: (_sessionId: string, keys?: string[]) => {
      if (!keys?.length) return { ...state };
      const out: Record<string, unknown> = {};
      for (const key of keys) {
        if (key in state) out[key] = state[key];
      }
      return out;
    },
  } as unknown as SessionStateService;
}
/*__jait_scope_open__*/{

try {
await (async()=>{

    const result = resolveThreadSelectionDefaults({
      userId: "user-1",
      sessionId: "session-1",
      userService: makeUserService("codex"),
    });

    __jait_captureType(0, (result.providerId));
    __jait_captureType(1, (result.model));
  
})();

} finally {

}
}

break;
}
case "tailstatic_packages_gateway_src_services_thread_defaults_test_ts_110_3": {


function makeUserService(chatProvider: UserSettingsRecord["chatProvider"]): UserService {
  return {
    getSettings: vi.fn((_userId: string): UserSettingsRecord => ({
      userId: _userId,
      theme: "system",
      apiKeys: {},
      disabledTools: [],
      sttProvider: "whisper",
      chatProvider,
      jaitBackend: "openai",
      recentModels: [],
      workspacePickerPath: null,
      workspacePickerNodeId: null,
      updatedAt: new Date().toISOString(),
    })),
  } as unknown as UserService;
}
function makeSessionState(state: Record<string, unknown>): SessionStateService {
  return {
    get: (_sessionId: string, keys?: string[]) => {
      if (!keys?.length) return { ...state };
      const out: Record<string, unknown> = {};
      for (const key of keys) {
        if (key in state) out[key] = state[key];
      }
      return out;
    },
  } as unknown as SessionStateService;
}
/*__jait_scope_open__*/{

try {
await (async()=>{

    const sessionState = makeSessionState({ "chat.provider": "codex", "chat.providerRuntimeMode": "supervised" });
    const defaults = resolveThreadSelectionDefaults({ sessionId: "origin", sessionState });
    __jait_capture(0, (defaults.providerId));
    __jait_capture(1, (defaults));

})();

} finally {

}
}

break;
}
case "tailstatic_packages_gateway_src_services_thread_defaults_test_ts_117_3": {


function makeUserService(chatProvider: UserSettingsRecord["chatProvider"]): UserService {
  return {
    getSettings: vi.fn((_userId: string): UserSettingsRecord => ({
      userId: _userId,
      theme: "system",
      apiKeys: {},
      disabledTools: [],
      sttProvider: "whisper",
      chatProvider,
      jaitBackend: "openai",
      recentModels: [],
      workspacePickerPath: null,
      workspacePickerNodeId: null,
      updatedAt: new Date().toISOString(),
    })),
  } as unknown as UserService;
}
function makeSessionState(state: Record<string, unknown>): SessionStateService {
  return {
    get: (_sessionId: string, keys?: string[]) => {
      if (!keys?.length) return { ...state };
      const out: Record<string, unknown> = {};
      for (const key of keys) {
        if (key in state) out[key] = state[key];
      }
      return out;
    },
  } as unknown as SessionStateService;
}
/*__jait_scope_open__*/{

try {
await (async()=>{

    const result = resolveChatSelection({
      userId: "user-1",
      sessionId: "session-1",
      sessionState: makeSessionState({
        "chat.provider": "codex",
        "chat.providerRuntimeMode": "supervised",
      }),
    });
    __jait_capture(0, (result));
  
})();

} finally {

}
}

break;
}
case "tailstatic_packages_gateway_src_services_thread_defaults_test_ts_126_3": {


function makeUserService(chatProvider: UserSettingsRecord["chatProvider"]): UserService {
  return {
    getSettings: vi.fn((_userId: string): UserSettingsRecord => ({
      userId: _userId,
      theme: "system",
      apiKeys: {},
      disabledTools: [],
      sttProvider: "whisper",
      chatProvider,
      jaitBackend: "openai",
      recentModels: [],
      workspacePickerPath: null,
      workspacePickerNodeId: null,
      updatedAt: new Date().toISOString(),
    })),
  } as unknown as UserService;
}
function makeSessionState(state: Record<string, unknown>): SessionStateService {
  return {
    get: (_sessionId: string, keys?: string[]) => {
      if (!keys?.length) return { ...state };
      const out: Record<string, unknown> = {};
      for (const key of keys) {
        if (key in state) out[key] = state[key];
      }
      return out;
    },
  } as unknown as SessionStateService;
}
/*__jait_scope_open__*/{

try {
await (async()=>{

    const result = resolveThreadSelectionDefaults({
      userId: "user-1",
      sessionId: "session-1",
      sessionState: makeSessionState({
        "chat.provider": "codex",
        "chat.providerRuntimeMode": "yolo",
      }),
    });
    __jait_captureType(0, (result.runtimeMode));
  
})();

} finally {

}
}

break;
}
case "tailstatic_packages_gateway_src_services_thread_defaults_test_ts_138_3": {


function makeUserService(chatProvider: UserSettingsRecord["chatProvider"]): UserService {
  return {
    getSettings: vi.fn((_userId: string): UserSettingsRecord => ({
      userId: _userId,
      theme: "system",
      apiKeys: {},
      disabledTools: [],
      sttProvider: "whisper",
      chatProvider,
      jaitBackend: "openai",
      recentModels: [],
      workspacePickerPath: null,
      workspacePickerNodeId: null,
      updatedAt: new Date().toISOString(),
    })),
  } as unknown as UserService;
}
function makeSessionState(state: Record<string, unknown>): SessionStateService {
  return {
    get: (_sessionId: string, keys?: string[]) => {
      if (!keys?.length) return { ...state };
      const out: Record<string, unknown> = {};
      for (const key of keys) {
        if (key in state) out[key] = state[key];
      }
      return out;
    },
  } as unknown as SessionStateService;
}
/*__jait_scope_open__*/{

try {
await (async()=>{

    const result = resolveChatSelection({
      userId: "user-1",
      sessionId: "session-1",
      sessionState: makeSessionState({
        "chat.provider": "claude-code",
        "chat.providerRuntimeMode": "full-access",
        "chat.cliModels": {
          "claude-code": "  claude-sonnet-4-6  ",
          codex: "gpt-5-codex",
        },
      }),
    });
    __jait_capture(0, (result));
  
})();

} finally {

}
}

break;
}
case "tailstatic_packages_gateway_src_services_thread_defaults_test_ts_158_3": {


function makeUserService(chatProvider: UserSettingsRecord["chatProvider"]): UserService {
  return {
    getSettings: vi.fn((_userId: string): UserSettingsRecord => ({
      userId: _userId,
      theme: "system",
      apiKeys: {},
      disabledTools: [],
      sttProvider: "whisper",
      chatProvider,
      jaitBackend: "openai",
      recentModels: [],
      workspacePickerPath: null,
      workspacePickerNodeId: null,
      updatedAt: new Date().toISOString(),
    })),
  } as unknown as UserService;
}
function makeSessionState(state: Record<string, unknown>): SessionStateService {
  return {
    get: (_sessionId: string, keys?: string[]) => {
      if (!keys?.length) return { ...state };
      const out: Record<string, unknown> = {};
      for (const key of keys) {
        if (key in state) out[key] = state[key];
      }
      return out;
    },
  } as unknown as SessionStateService;
}
/*__jait_scope_open__*/{

try {
await (async()=>{

    const result = resolveThreadSelectionDefaults({
      userId: "user-1",
      sessionId: "session-1",
      userService: makeUserService("jait"),
      sessionState: makeSessionState({
        "chat.provider": "codex",
        "chat.cliModels": {
          jait: "jait://ollama/legacy-ollama/deepseek-v4.1-flash%3Acloud",
          "claude-code": "claude-sonnet-4-6",
        },
      }),
    });

    // The chat is on codex but only remembers jait/claude models. Those must
    // not be borrowed: the caller has to ask the user for a codex model.
    __jait_capture(0, (result.providerId));
    __jait_captureType(1, (result.model));
  
})();

} finally {

}
}

break;
}
case "tailstatic_packages_gateway_src_services_thread_defaults_test_ts_178_3": {


function makeUserService(chatProvider: UserSettingsRecord["chatProvider"]): UserService {
  return {
    getSettings: vi.fn((_userId: string): UserSettingsRecord => ({
      userId: _userId,
      theme: "system",
      apiKeys: {},
      disabledTools: [],
      sttProvider: "whisper",
      chatProvider,
      jaitBackend: "openai",
      recentModels: [],
      workspacePickerPath: null,
      workspacePickerNodeId: null,
      updatedAt: new Date().toISOString(),
    })),
  } as unknown as UserService;
}
function makeSessionState(state: Record<string, unknown>): SessionStateService {
  return {
    get: (_sessionId: string, keys?: string[]) => {
      if (!keys?.length) return { ...state };
      const out: Record<string, unknown> = {};
      for (const key of keys) {
        if (key in state) out[key] = state[key];
      }
      return out;
    },
  } as unknown as SessionStateService;
}
/*__jait_scope_open__*/{

try {
await (async()=>{

    const empty = resolveThreadSelectionDefaults({
      userId: "user-1",
      sessionId: "session-1",
      sessionState: makeSessionState({
        "chat.provider": "codex",
        "chat.cliModels": { codex: "   " },
      }),
    });
    __jait_captureType(0, (empty.model));

    const nonObject = resolveThreadSelectionDefaults({
      userId: "user-1",
      sessionId: "session-1",
      sessionState: makeSessionState({
        "chat.provider": "codex",
        "chat.cliModels": ["codex", "gpt-5-codex"],
      }),
    });
    __jait_captureType(1, (nonObject.model));
  
})();

} finally {

}
}

break;
}
case "tailstatic_packages_gateway_src_services_thread_defaults_test_ts_200_3": {


function makeUserService(chatProvider: UserSettingsRecord["chatProvider"]): UserService {
  return {
    getSettings: vi.fn((_userId: string): UserSettingsRecord => ({
      userId: _userId,
      theme: "system",
      apiKeys: {},
      disabledTools: [],
      sttProvider: "whisper",
      chatProvider,
      jaitBackend: "openai",
      recentModels: [],
      workspacePickerPath: null,
      workspacePickerNodeId: null,
      updatedAt: new Date().toISOString(),
    })),
  } as unknown as UserService;
}
function makeSessionState(state: Record<string, unknown>): SessionStateService {
  return {
    get: (_sessionId: string, keys?: string[]) => {
      if (!keys?.length) return { ...state };
      const out: Record<string, unknown> = {};
      for (const key of keys) {
        if (key in state) out[key] = state[key];
      }
      return out;
    },
  } as unknown as SessionStateService;
}
/*__jait_scope_open__*/{

try {
await (async()=>{

    const result = resolveThreadSelectionDefaults({
      sessionId: "session-1",
      sessionState: makeSessionState({
        "chat.cliModels": { codex: "gpt-5-codex" },
      }),
    });
    __jait_capture(0, (result));
  
})();

} finally {

}
}

break;
}
case "tailstatic_packages_gateway_src_services_thread_defaults_test_ts_214_3": {


function makeUserService(chatProvider: UserSettingsRecord["chatProvider"]): UserService {
  return {
    getSettings: vi.fn((_userId: string): UserSettingsRecord => ({
      userId: _userId,
      theme: "system",
      apiKeys: {},
      disabledTools: [],
      sttProvider: "whisper",
      chatProvider,
      jaitBackend: "openai",
      recentModels: [],
      workspacePickerPath: null,
      workspacePickerNodeId: null,
      updatedAt: new Date().toISOString(),
    })),
  } as unknown as UserService;
}
function makeSessionState(state: Record<string, unknown>): SessionStateService {
  return {
    get: (_sessionId: string, keys?: string[]) => {
      if (!keys?.length) return { ...state };
      const out: Record<string, unknown> = {};
      for (const key of keys) {
        if (key in state) out[key] = state[key];
      }
      return out;
    },
  } as unknown as SessionStateService;
}
/*__jait_scope_open__*/{

try {
await (async()=>{

    let receivedSessionId: string | undefined;
    const sessionState = {
      get: (sessionId: string) => {
        receivedSessionId = sessionId;
        return {};
      },
    } as unknown as SessionStateService;

    resolveThreadSelectionDefaults({
      userId: "user-1",
      sessionId: "  session-7  ",
      userService: makeUserService("codex"),
      sessionState,
    });

    __jait_capture(0, (receivedSessionId));
  
})();

} finally {

}
}

break;
}
case "tailstatic_packages_gateway_src_services_thread_defaults_test_ts_233_3": {


function makeUserService(chatProvider: UserSettingsRecord["chatProvider"]): UserService {
  return {
    getSettings: vi.fn((_userId: string): UserSettingsRecord => ({
      userId: _userId,
      theme: "system",
      apiKeys: {},
      disabledTools: [],
      sttProvider: "whisper",
      chatProvider,
      jaitBackend: "openai",
      recentModels: [],
      workspacePickerPath: null,
      workspacePickerNodeId: null,
      updatedAt: new Date().toISOString(),
    })),
  } as unknown as UserService;
}
function makeSessionState(state: Record<string, unknown>): SessionStateService {
  return {
    get: (_sessionId: string, keys?: string[]) => {
      if (!keys?.length) return { ...state };
      const out: Record<string, unknown> = {};
      for (const key of keys) {
        if (key in state) out[key] = state[key];
      }
      return out;
    },
  } as unknown as SessionStateService;
}
/*__jait_scope_open__*/{

try {
await (async()=>{

    const result = resolveThreadSelectionDefaults({
      userId: "user-1",
      sessionId: "session-1",
      sessionState: makeSessionState({
        "chat.provider": "claude-code",
        "chat.reasoningEffort": "xhigh",
      }),
    });

    __jait_capture(0, (result.reasoningEffort));
  
})();

} finally {

}
}

break;
}
case "tailstatic_packages_gateway_src_services_thread_defaults_test_ts_246_3": {


function makeUserService(chatProvider: UserSettingsRecord["chatProvider"]): UserService {
  return {
    getSettings: vi.fn((_userId: string): UserSettingsRecord => ({
      userId: _userId,
      theme: "system",
      apiKeys: {},
      disabledTools: [],
      sttProvider: "whisper",
      chatProvider,
      jaitBackend: "openai",
      recentModels: [],
      workspacePickerPath: null,
      workspacePickerNodeId: null,
      updatedAt: new Date().toISOString(),
    })),
  } as unknown as UserService;
}
function makeSessionState(state: Record<string, unknown>): SessionStateService {
  return {
    get: (_sessionId: string, keys?: string[]) => {
      if (!keys?.length) return { ...state };
      const out: Record<string, unknown> = {};
      for (const key of keys) {
        if (key in state) out[key] = state[key];
      }
      return out;
    },
  } as unknown as SessionStateService;
}
/*__jait_scope_open__*/{

try {
await (async()=>{

    const result = resolveThreadSelectionDefaults({
      userId: "user-1",
      sessionId: "session-1",
      sessionState: makeSessionState({
        "chat.provider": "claude-code",
        "chat.reasoningEffort": "high; rm -rf /",
      }),
    });

    __jait_captureType(0, (result.reasoningEffort));
  
})();

} finally {

}
}

break;
}
case "tailstatic_packages_gateway_src_services_thread_defaults_test_ts_261_3": {


function makeUserService(chatProvider: UserSettingsRecord["chatProvider"]): UserService {
  return {
    getSettings: vi.fn((_userId: string): UserSettingsRecord => ({
      userId: _userId,
      theme: "system",
      apiKeys: {},
      disabledTools: [],
      sttProvider: "whisper",
      chatProvider,
      jaitBackend: "openai",
      recentModels: [],
      workspacePickerPath: null,
      workspacePickerNodeId: null,
      updatedAt: new Date().toISOString(),
    })),
  } as unknown as UserService;
}
function makeSessionState(state: Record<string, unknown>): SessionStateService {
  return {
    get: (_sessionId: string, keys?: string[]) => {
      if (!keys?.length) return { ...state };
      const out: Record<string, unknown> = {};
      for (const key of keys) {
        if (key in state) out[key] = state[key];
      }
      return out;
    },
  } as unknown as SessionStateService;
}
/*__jait_scope_open__*/{

try {
await (async()=>{

    __jait_capture(0, (normalizeReasoningEffort("high")));
    __jait_capture(1, (normalizeReasoningEffort("  xhigh  ")));
    __jait_capture(2, (normalizeReasoningEffort("max")));
    __jait_capture(3, (normalizeReasoningEffort("thought-level.2")));
  
})();

} finally {

}
}

break;
}
case "tailstatic_packages_gateway_src_services_thread_defaults_test_ts_268_3": {


function makeUserService(chatProvider: UserSettingsRecord["chatProvider"]): UserService {
  return {
    getSettings: vi.fn((_userId: string): UserSettingsRecord => ({
      userId: _userId,
      theme: "system",
      apiKeys: {},
      disabledTools: [],
      sttProvider: "whisper",
      chatProvider,
      jaitBackend: "openai",
      recentModels: [],
      workspacePickerPath: null,
      workspacePickerNodeId: null,
      updatedAt: new Date().toISOString(),
    })),
  } as unknown as UserService;
}
function makeSessionState(state: Record<string, unknown>): SessionStateService {
  return {
    get: (_sessionId: string, keys?: string[]) => {
      if (!keys?.length) return { ...state };
      const out: Record<string, unknown> = {};
      for (const key of keys) {
        if (key in state) out[key] = state[key];
      }
      return out;
    },
  } as unknown as SessionStateService;
}
/*__jait_scope_open__*/{

try {
await (async()=>{

    __jait_captureType(0, (normalizeReasoningEffort("")));
    __jait_captureType(1, (normalizeReasoningEffort("   ")));
    __jait_captureType(2, (normalizeReasoningEffort("-leading-dash")));
    __jait_captureType(3, (normalizeReasoningEffort("has space")));
    __jait_captureType(4, (normalizeReasoningEffort("x".repeat(65))));
    __jait_captureType(5, (normalizeReasoningEffort(null)));
    __jait_captureType(6, (normalizeReasoningEffort(7)));
  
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
