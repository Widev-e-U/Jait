// Translated fixture from packages/gateway/src/routes/chat-pagination.test.ts; expected literals are in tail_static.rs.

import { openDatabase, migrateDatabase } from "../../../../packages/gateway/src/db/index.js";
import { messageContextMetadata as messageContextMetadataTable, messages as messagesTable } from "../../../../packages/gateway/src/db/schema.js";
import { persistedMessageWindow } from "../../../../packages/gateway/src/routes/chat.js";
import { createRequire as __jait_createRequire } from 'node:module';
import { observe as __jait_observe } from '../tailtransport.ts';
import { mkdir as __jait_mkdir } from 'node:fs/promises';
import { fileURLToPath as __jait_fileURLToPath } from 'node:url';
const __jait_original_url=new URL("../../../../packages/gateway/src/routes/chat-pagination.test.ts",import.meta.url).href;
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
case "tailstatic_packages_gateway_src_routes_chat_pagination_test_ts_14_3": {

const { and, desc, eq, sql } = await import((typeof Bun!=="undefined"?Bun.resolveSync("drizzle-orm", __jait_original_dir):__jait_require.resolve("drizzle-orm")));
/*__jait_scope_open__*/{
async function setupDb() {
    const { db, sqlite } = await openDatabase(":memory:");
    migrateDatabase(sqlite);
    return { db, sqlite };
  }

try {
await (async()=>{

    const { db, sqlite } = await setupDb();
    try {
      const sessionId = "sess-pag-1";
      // Mix normal visible rows, tool rows, inline-terminal-receipt rows, and timestamp ties.
      const rows = [
        { id: "m-01", role: "user", content: "v0", segments: null, createdAt: "2026-01-01T00:00:00.000Z" },
        { id: "m-02", role: "tool", content: "hidden-tool", segments: null, createdAt: "2026-01-01T00:00:01.000Z" },
        { id: "m-03", role: "assistant", content: "v1", segments: null, createdAt: "2026-01-01T00:00:02.000Z" },
        // Identical createdAt tie-breaker: m-04a must precede m-04b and m-04c.
        { id: "m-04c", role: "user", content: "v4", segments: null, createdAt: "2026-01-01T00:00:03.000Z" },
        { id: "m-04a", role: "user", content: "v2", segments: null, createdAt: "2026-01-01T00:00:03.000Z" },
        { id: "m-04b", role: "assistant", content: "v3", segments: null, createdAt: "2026-01-01T00:00:03.000Z" },
        { id: "m-05", role: "system", content: "hidden-receipt", segments: '"inline-terminal-receipt"', createdAt: "2026-01-01T00:00:04.000Z" },
        { id: "m-06", role: "system", content: "v5", segments: null, createdAt: "2026-01-01T00:00:05.000Z" },
        { id: "m-07", role: "user", content: "v6", segments: null, createdAt: "2026-01-01T00:00:06.000Z" },
        { id: "m-08", role: "assistant", content: "v7", segments: null, createdAt: "2026-01-01T00:00:07.000Z" },
        { id: "m-09", role: "user", content: "v8", segments: null, createdAt: "2026-01-01T00:00:08.000Z" },
        { id: "m-10", role: "assistant", content: "v9", segments: null, createdAt: "2026-01-01T00:00:09.000Z" },
      ];
      for (const row of rows) {
        db.insert(messagesTable).values({ sessionId, ...row }).run();
      }

      // Page 1: initial tail load (limit=3, before=undefined -> scanFromTail = true: fromTailOffset=0 < start=7)
      const p1 = persistedMessageWindow(db, sessionId, 3);
      __jait_capture(0, (p1.total));
      __jait_capture(1, (p1.hasMore));
      __jait_capture(2, (p1.messages.map((m) => [m.id, m.content])), ([
        [`${sessionId}-7`, "v7"],
        [`${sessionId}-8`, "v8"],
        [`${sessionId}-9`, "v9"],
      ]));

      // Page 2: tail-side older page (before=7, limit=3 -> start=4, fromTailOffset=3 < 4 -> scanFromTail = true)
      const p2 = persistedMessageWindow(db, sessionId, 3, 7);
      __jait_capture(3, (p2.total));
      __jait_capture(4, (p2.hasMore));
      __jait_capture(5, (p2.messages.map((m) => [m.id, m.content])), ([
        [`${sessionId}-4`, "v4"],
        [`${sessionId}-5`, "v5"],
        [`${sessionId}-6`, "v6"],
      ]));

      // Page 3: head-side older page (before=4, limit=3 -> start=1, fromTailOffset=6 >= 1 -> scanFromTail = false)
      const p3 = persistedMessageWindow(db, sessionId, 3, 4);
      __jait_capture(6, (p3.total));
      __jait_capture(7, (p3.hasMore));
      __jait_capture(8, (p3.messages.map((m) => [m.id, m.content])), ([
        [`${sessionId}-1`, "v1"],
        [`${sessionId}-2`, "v2"],
        [`${sessionId}-3`, "v3"],
      ]));

      // Page 4: final oldest page (before=1, limit=3 -> start=0, end=1)
      const p4 = persistedMessageWindow(db, sessionId, 3, 1);
      __jait_capture(9, (p4.total));
      __jait_capture(10, (p4.hasMore));
      __jait_capture(11, (p4.messages.map((m) => [m.id, m.content])), ([
        [`${sessionId}-0`, "v0"],
      ]));

      // Boundary: before=0 or limit=0 returns empty slice with accurate total
      const emptyBefore = persistedMessageWindow(db, sessionId, 3, 0);
      __jait_capture(12, (emptyBefore));

      const emptyLimit = persistedMessageWindow(db, sessionId, 0);
      __jait_capture(13, (emptyLimit));
    } finally {
      sqlite.close();
    }
  
})();

} finally {

}
}

break;
}
case "tailstatic_packages_gateway_src_routes_chat_pagination_test_ts_87_3": {

const { and, desc, eq, sql } = await import((typeof Bun!=="undefined"?Bun.resolveSync("drizzle-orm", __jait_original_dir):__jait_require.resolve("drizzle-orm")));
/*__jait_scope_open__*/{
async function setupDb() {
    const { db, sqlite } = await openDatabase(":memory:");
    migrateDatabase(sqlite);
    return { db, sqlite };
  }

try {
await (async()=>{

    const { db, sqlite } = await setupDb();
    try {
      const sessionId = "sess-pag-2";
      for (let i = 0; i < 6; i++) {
        db.insert(messagesTable).values({
          id: `m-${i}`,
          sessionId,
          role: i % 2 === 0 ? "user" : "assistant",
          content: `msg-${i}`,
          createdAt: `2026-01-01T00:00:0${i}.000Z`,
        }).run();
      }

      const result = persistedMessageWindow(db, sessionId, 2, undefined, "m-5");
      __jait_capture(0, (result.total));
      __jait_capture(1, (result.hasMore));
      __jait_capture(2, (result.messages.map((m) => [m.id, m.content])), ([
        [`${sessionId}-3`, "msg-3"],
        [`${sessionId}-4`, "msg-4"],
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
case "tailstatic_packages_gateway_src_routes_chat_pagination_test_ts_113_3": {

const { and, desc, eq, sql } = await import((typeof Bun!=="undefined"?Bun.resolveSync("drizzle-orm", __jait_original_dir):__jait_require.resolve("drizzle-orm")));
/*__jait_scope_open__*/{
async function setupDb() {
    const { db, sqlite } = await openDatabase(":memory:");
    migrateDatabase(sqlite);
    return { db, sqlite };
  }

try {
await (async()=>{

    const { db, sqlite } = await setupDb();
    try {
      const visibleWhere = and(
        eq(messagesTable.sessionId, "sess-plan"),
        sql`${messagesTable.role} <> 'tool'`,
        sql`not (${messagesTable.role} = 'system' and coalesce(${messagesTable.segments}, '') = ${sql.raw(`'"inline-terminal-receipt"'`)})`,
      );

      const countSql = db
        .select({ count: sql<number>`count(*)` })
        .from(messagesTable)
        .where(visibleWhere)
        .toSQL();
      const countPlan = sqlite
        .prepare(`EXPLAIN QUERY PLAN ${countSql.sql}`)
        .all(...(countSql.params as string[])) as Array<{ detail: string }>;
      __jait_capture(0, (countPlan.some((row) => row.detail.includes("idx_messages_session_visible"))));

      const pageSql = db
        .select({
          id: messagesTable.id,
          role: messagesTable.role,
          content: messagesTable.content,
          hasMemoryProvenance: messageContextMetadataTable.hasMemoryProvenance,
        })
        .from(messagesTable)
        .leftJoin(messageContextMetadataTable, eq(messageContextMetadataTable.messageId, messagesTable.id))
        .where(visibleWhere)
        .orderBy(desc(messagesTable.createdAt), desc(messagesTable.id))
        .limit(5)
        .offset(0)
        .toSQL();
      const pagePlan = sqlite
        .prepare(`EXPLAIN QUERY PLAN ${pageSql.sql}`)
        .all(...(pageSql.params as string[])) as Array<{ detail: string }>;
      __jait_capture(1, (pagePlan.some((row) => row.detail.includes("idx_messages_session_visible"))));
      __jait_capture(2, (pagePlan.some((row) => row.detail.includes("USE TEMP B-TREE"))));
    } finally {
      sqlite.close();
    }
  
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
