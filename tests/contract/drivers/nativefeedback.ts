import {NotificationService} from '../../../packages/gateway/src/services/notifications.ts';
import {UsageRateLimitError, UsageRefreshCache} from '../../../packages/gateway/src/services/usage-refresh-cache.ts';
import {summarizeProviderUsage} from '../../../packages/gateway/src/services/usage-summary.ts';
export async function dispatch(call:any) {
  if (call.op === 'nativefeedback.acpRetryTrace') {
    const { AcpProvider } = await import('../../../packages/gateway/src/providers/acp-provider.ts');
    const { mkdtempSync, readFileSync } = await import('node:fs');
    const { join } = await import('node:path');
    const { fileURLToPath } = await import('node:url');
    const fixture = fileURLToPath(new URL('../fixtures/acp-retry.mjs', import.meta.url));
    const directory = mkdtempSync(join(call.workDir, 'reference-'));
    const tracePath = join(directory, 'prompts');
    const provider = new AcpProvider({
      id: 'retry-fixture', name: 'Retry fixture', description: 'Simulated provider delays',
      command: process.execPath, args: [fixture, call.scenario, tracePath],
    });
    const trace: unknown[] = [];
    const unsubscribe = provider.onEvent(event => {
      if (event.type === 'provider_retry') trace.push(['retry', event.reason, event.attempt, event.delayMs]);
      else if (event.type === 'token') trace.push(['token', event.content]);
      else if (event.type === 'activity' && event.kind === 'available_commands_update') trace.push(['commands']);
    });
    let id: string | undefined;
    try {
      const session = await provider.startSession({ threadId:'fixture', workingDirectory:directory, mode:'full-access' });
      id = session.id;
      let completed = true;
      try {
        await provider.sendTurn(id, 'Check retry sequencing');
      } catch (error) {
        if (call.scenario !== 'content' || !(error instanceof Error) || !error.message.includes('Rate limited')) throw error;
        completed = false;
      }
      return { trace, completed, prompts: readFileSync(tracePath, 'utf8').trim().split('\n').length };
    } finally {
      unsubscribe();
      if (id) await provider.stopSession(id, { awaitExit: true });
    }
  }
  const RealDate=Date;let now=call.now;
  globalThis.Date=class extends RealDate {
    constructor(...args:any[]){super(...(args.length?args:[now]) as [any]);}
    static now(){return new RealDate(now).getTime();}
  } as DateConstructor;
  try {
    if (call.op === 'nativefeedback.openRouter') {
      const { backendUsageRefresher } = await import('../../../packages/gateway/src/services/backend-usage.ts');
      const refresh = backendUsageRefresher();
      const original = globalThis.fetch;
      const trace: unknown[] = [];
      const results: unknown[] = [];
      try {
        for (const [index, item] of call.cases.entries()) {
          globalThis.fetch = (async (url: string, init?: RequestInit) => {
            trace.push([url, init?.redirect, new Headers(init?.headers).get("Authorization") === "Bearer fixture", !!init?.signal]);
            return Response.json(item.body, { status: item.status ?? 200 });
          }) as typeof fetch;
          const { openRouterKeyUsage, error } = await refresh.openRouter(
            "fixture-" + index, item.missing ? undefined : "fixture",
          );
          results.push(openRouterKeyUsage ?? error?.message);
        }
        return { trace, results };
      } finally {
        globalThis.fetch = original;
      }
    }
    if (call.op === 'nativefeedback.summary') {
      const { nodeNames, providerTypeLabels, providerTypeIcons, usageSupportedTypes, ...options } = call.options;
      return summarizeProviderUsage(call.accounts, call.quotas, {
        ...options,
        nodeNames: new Map(Object.entries(nodeNames ?? {}) as [string, string][]),
        providerTypeLabels: new Map(Object.entries(providerTypeLabels ?? {}) as [string, string][]),
        providerTypeIcons: new Map(Object.entries(providerTypeIcons ?? {}) as [string, string][]),
        usageSupportedTypes: new Set<string>(usageSupportedTypes),
      });
    }
    if (call.op === 'nativefeedback.providerRetryPolicy') {
      const retry = await import('../../../packages/gateway/src/providers/provider-retry.ts');
      return call.cases.map((input: { status?: number; message?: string }) => {
        const classification = retry.classifyProviderRetryableError(input);
        const delay = classification && retry.providerRetryDelayMs(2, classification.retryAfterMs);
        const notice = classification && retry.formatProviderRetryMessage({
          reason: classification.reason, attempt: 2, maxAttempts: retry.MAX_PROVIDER_RETRY_ATTEMPTS,
          delayMs: delay!, detail: classification.detail,
        });
        return { wait: retry.parseRetryAfterTextMs(input.message), classification, delay, notice };
      });
    }
    if (call.op === 'nativefeedback.providerRetryAfter') {
      const { parseRetryAfterMs } = await import('../../../packages/gateway/src/providers/provider-retry.ts');
      return call.headers.map((header: string | null) => parseRetryAfterMs(header));
    }
    if (call.op === 'nativefeedback.retryAfter') {
      return call.headers.map((header: string | null) => {
        const error = new UsageRateLimitError(call.provider, header, now);
        return { message: error.message, retryAt: error.retryAt };
      });
    }
    if(call.op==='nativefeedback.cache'){
      const cache=new UsageRefreshCache(()=>now);
      const handles=new Map<string,Promise<any>>();const releases=new Map<string,()=>void>();const loads:string[]=[];const results:any[]=[];
      const run=(step:any)=>{
        const promise=cache.run(step.key,async()=>{
          loads.push(step.handle);
          if(step.hold)await new Promise<void>(resolve=>releases.set(step.handle,resolve));
          if(step.errorRetryAt!==undefined)throw new UsageRateLimitError('Claude',new RealDate(step.errorRetryAt).toUTCString(),now);
          if(step.error)throw new Error(step.error);
          return step.value;
        },{force:step.force,failed:step.failed?()=>true:undefined,retryAt:()=>step.valueRetryAt});
        // Install a rejection observer immediately, as a caller would.
        promise.catch(()=>{});
        const sameAs=[...handles].find(([,p])=>p===promise)?.[0]??null;
        handles.set(step.handle,promise);return {sameAs};
      };
      for(const step of call.steps){
        if(step.op==='run')results.push(run(step));
        else if(step.op==='time'){now=step.now;results.push(null);}
        else if(step.op==='release'){releases.get(step.handle)!();results.push(null);}
        else if(step.op==='await'){try{results.push({ok:await handles.get(step.handle)});}catch(e){results.push({error:(e as Error).message});}}
        else if(step.op==='bulk'){
          const batch=[];for(let i=0;i<step.count;i++){const handle='bulk'+i;run({key:handle,handle,value:i});batch.push(handles.get(handle));}
          await Promise.all(batch);results.push(null);
        }else throw new Error('unknown step');
        for(let i=0;i<6;i++)await Promise.resolve();
      }
      return {results,loads};
    }
    const events:any[]=[];const callbacks=new Map<string,(payload:any)=>void>();const subscriptions=new Map<string,()=>void>();
    let broadcastError=false;
    const service=new NotificationService({broadcastAll:(event:any)=>{
      events.push({kind:'broadcast',event:structuredClone(event)});
      if(broadcastError)throw new Error('broadcast failed');
    }} as any);
    const fired=new Set<string>();
    for(const [name,behavior] of Object.entries(call.sinks??{}) as Array<[string,any]>){
      callbacks.set(name,(payload:any)=>{
        events.push({kind:'sink',name,payload:structuredClone(payload)});
        if(behavior.op==='throw')throw new Error('sink failed');
        if(behavior.op==='mutate')payload[behavior.key]=behavior.value;
        if(!fired.has(name)){
          fired.add(name);
          if(behavior.op==='remove')subscriptions.get(behavior.alias)?.();
          if(behavior.op==='append')service.addSink(callbacks.get(behavior.name)!);
        }
      });
    }
    const results=[];
    for(const step of call.steps){
      try {
        if(step.op==='add')subscriptions.set(step.alias,service.addSink(callbacks.get(step.name)!));
        else if(step.op==='remove')subscriptions.get(step.alias)?.();
        else if(step.op==='send'){broadcastError=step.broadcastError??false;service.send(step.notification);}
        else if(step.op==='notify'){broadcastError=step.broadcastError??false;(service as any)[step.level](step.title,step.body,step.link);}
        else throw new Error('unknown step');
        results.push(null);
      }catch(e){results.push({error:(e as Error).message});}
    }
    return {results,events};
  }finally{globalThis.Date=RealDate;}
}
