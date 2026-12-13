// Translated fixture from packages/gateway/src/surfaces/browser-cursor.integration.test.ts; expected literals are in tail_static.rs.

import { clickWithVisibleCursor, readBrowserClickReview, type CursorPage } from "../../../../packages/gateway/src/surfaces/browser-cursor.cjs";
import { createRequire as __jait_createRequire } from 'node:module';
import { observe as __jait_observe } from '../tailtransport.ts';
import { mkdir as __jait_mkdir } from 'node:fs/promises';
import { fileURLToPath as __jait_fileURLToPath } from 'node:url';
const __jait_original_url=new URL("../../../../packages/gateway/src/surfaces/browser-cursor.integration.test.ts",import.meta.url).href;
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
case "tailstatic_packages_gateway_src_surfaces_browser_cursor_integration_test_ts_6_3": {

const { chromium } = await import((typeof Bun!=="undefined"?Bun.resolveSync("playwright", __jait_original_dir):__jait_require.resolve("playwright")));
/*__jait_source_gate__ skipIf process.env["JAIT_BROWSER_INTEGRATION"] !== "1" */
/*__jait_scope_open__*/{

try {
await (async()=>{

    const browser = await chromium.launch({ headless: true });
    try {
      const page = await browser.newPage({ viewport: { width: 600, height: 400 } });
      await page.setContent('<button id="target" style="position:absolute;left:300px;top:200px;width:100px;height:40px" onclick="this.textContent=\'clicked\'">click</button>');
      const agentPage: CursorPage = {
        locator: selector => page.locator(selector),
        evaluate: (fn, ...args) => page.evaluate(fn, args[0]),
        click: selector => page.click(selector),
        mouse: { move: async (x, y) => {
          await page.mouse.move(x, y);
          await page.mouse.move(20, 30);
        } },
      };
      await clickWithVisibleCursor(agentPage, "#target");
      const cursor = page.locator("#__jait_agent_cursor__");
      await __jait_captureResolved(0, (cursor.evaluate(element => (element as HTMLElement).style.transform)));
      await page.mouse.move(80, 90);
      await __jait_captureResolved(1, (cursor.evaluate(element => (element as HTMLElement).style.transform)));
      __jait_capture(2, (await page.locator("#target").textContent()));
    } finally {
      await browser.close();
    }
  
})();

} finally {

}
}

break;
}
case "tailstatic_packages_gateway_src_surfaces_browser_cursor_integration_test_ts_31_3": {

const { chromium } = await import((typeof Bun!=="undefined"?Bun.resolveSync("playwright", __jait_original_dir):__jait_require.resolve("playwright")));
/*__jait_source_gate__ skipIf process.env["JAIT_BROWSER_INTEGRATION"] !== "1" */
/*__jait_scope_open__*/{

try {
await (async()=>{

    const browser = await chromium.launch({ headless: true });
    try {
      const page = await browser.newPage();
      await page.setContent('<button id="save" onclick="this.textContent=\'Saved\'">Save</button>');
      const guard = { documentUrl: page.url(), documentTimeOrigin: await page.evaluate(() => performance.timeOrigin), tagName: "button", name: "Save", text: "Save" };
      await clickWithVisibleCursor(page as unknown as CursorPage, "#save", undefined, guard);
      __jait_capture(0, (await page.locator("#save").textContent()));
      await __jait_rejected(1, clickWithVisibleCursor(page as unknown as CursorPage, "#save", undefined, guard));
      __jait_capture(2, (await page.locator("#save").textContent()));
      await page.setContent('<button id="save">Save</button><button id="save">Save</button>');
      await __jait_rejected(3, clickWithVisibleCursor(page as unknown as CursorPage, "#save", undefined, guard));
      await page.setContent('<button id="save">Save</button>');
      await __jait_rejected(4, clickWithVisibleCursor(page as unknown as CursorPage, "#save", undefined, { ...guard, documentUrl: "https://other.test/" }));
    } finally {
      await browser.close();
    }
  
})();

} finally {

}
}

break;
}
case "tailstatic_packages_gateway_src_surfaces_browser_cursor_integration_test_ts_50_3": {

const { chromium } = await import((typeof Bun!=="undefined"?Bun.resolveSync("playwright", __jait_original_dir):__jait_require.resolve("playwright")));
/*__jait_source_gate__ skipIf process.env["JAIT_BROWSER_INTEGRATION"] !== "1" */
/*__jait_scope_open__*/{

try {
await (async()=>{

    const browser = await chromium.launch({ headless: true });
    try {
      const page = await browser.newPage();
      await page.setContent(`<form action="https://recipient.example/upload" method="post" onsubmit="event.preventDefault(); window.submitted = true">
        <input name="title" value="Approved text"><input name="token" type="hidden" value="secret-value">
        <button id="submit">Submit</button></form>`);
      const agentPage = page as unknown as CursorPage;
      const review = await readBrowserClickReview(agentPage, "#submit");
      __jait_capture(0, (review));
      const guard = { reviewOnly: true, review, documentUrl: page.url(), documentTimeOrigin: review.documentTimeOrigin, tagName: "", name: "", text: "" };
      await page.locator("form").evaluate(form => form.setAttribute("action", "https://other.example/upload"));
      await __jait_rejected(1, clickWithVisibleCursor(agentPage, "#submit", undefined, guard));
      __jait_captureType(2, (await page.evaluate(() => (window as unknown as { submitted?: boolean }).submitted)));
      await page.locator("form").evaluate(form => form.setAttribute("action", "https://recipient.example/upload"));
      await clickWithVisibleCursor(agentPage, "#submit", undefined, guard);
      __jait_capture(3, (await page.evaluate(() => (window as unknown as { submitted?: boolean }).submitted)));
    } finally { await browser.close(); }
  
})();

} finally {

}
}

break;
}
case "tailstatic_packages_gateway_src_surfaces_browser_cursor_integration_test_ts_71_3": {

const { chromium } = await import((typeof Bun!=="undefined"?Bun.resolveSync("playwright", __jait_original_dir):__jait_require.resolve("playwright")));
/*__jait_source_gate__ skipIf process.env["JAIT_BROWSER_INTEGRATION"] !== "1" */
/*__jait_scope_open__*/{

try {
await (async()=>{

    const browser = await chromium.launch({ headless: true });
    try {
      const page = await browser.newPage();
      await page.setContent('<button id="save" onclick="window.clicked=true">Save</button>');
      const guard = { documentUrl: page.url(), documentTimeOrigin: await page.evaluate(() => performance.timeOrigin), tagName: "button", name: "Save", text: "Save" };
      const agentPage: CursorPage = {
        locator: selector => page.locator(selector),
        evaluate: (fn, ...args) => page.evaluate(fn, args[0]),
        click: selector => page.click(selector),
        mouse: { move: async (x, y) => {
          await page.mouse.move(x, y);
          await page.locator("#save").evaluate(el => { el.textContent = "Delete"; });
        } },
      };
      await __jait_rejected(0, clickWithVisibleCursor(agentPage, "#save", undefined, guard));
      __jait_captureType(1, (await page.evaluate(() => (window as unknown as { clicked?: boolean }).clicked)));
      await page.locator("#save").evaluate(el => { el.textContent = "Save"; });
      const controller = new AbortController();
      agentPage.mouse!.move = async () => { controller.abort(); };
      await __jait_rejected(2, clickWithVisibleCursor(agentPage, "#save", controller.signal, guard));
      __jait_captureType(3, (await page.evaluate(() => (window as unknown as { clicked?: boolean }).clicked)));
    } finally {
      await browser.close();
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
