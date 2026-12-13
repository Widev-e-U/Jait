// Translated fixture from packages/gateway/src/routes/auth-methods.test.ts; expected literals are in tail_static.rs.


import { createHash } from "node:crypto";

import { loadConfig } from "../../../../packages/gateway/src/config.js";
import { migrateDatabase, openDatabase } from "../../../../packages/gateway/src/db/index.js";
import { UserService } from "../../../../packages/gateway/src/services/users.js";
import { registerAuthRoutes } from "../../../../packages/gateway/src/routes/auth.js";
import { vi } from '../tailmock.ts';
import { createRequire as __jait_createRequire } from 'node:module';
import { observe as __jait_observe } from '../tailtransport.ts';
import { mkdir as __jait_mkdir } from 'node:fs/promises';
import { fileURLToPath as __jait_fileURLToPath } from 'node:url';
const __jait_original_url=new URL("../../../../packages/gateway/src/routes/auth-methods.test.ts",import.meta.url).href;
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
case "tailstatic_packages_gateway_src_routes_auth_methods_test_ts_37_1_each0": {

const { default: cookie } = await import((typeof Bun!=="undefined"?Bun.resolveSync("@fastify/cookie", __jait_original_dir):__jait_require.resolve("@fastify/cookie")));
const { default: Fastify } = await import((typeof Bun!=="undefined"?Bun.resolveSync("fastify", __jait_original_dir):__jait_require.resolve("fastify")));
const { exportJWK, generateKeyPair, SignJWT } = await import((typeof Bun!=="undefined"?Bun.resolveSync("jose", __jait_original_dir):__jait_require.resolve("jose")));
const origin = "https://jait.example.test";
const issuer = "https://identity.example.test";
const password = "fixture-account-password";
const postHeaders = { origin };
async function openFixture(provider: { issuer: string; label?: string } = { issuer, label: "Work SSO" }) {
  const { db, sqlite } = await openDatabase(":memory:");
  migrateDatabase(sqlite);
  const users = new UserService(db);
  const owner = users.createUser("workstation-owner", password);
  const teammate = users.createUser("invited-teammate", password);
  const app = Fastify();
  app.register(cookie);
  registerAuthRoutes(app, {
    ...loadConfig(), authOrigin: origin,
    authOidc: { ...provider, clientId: "jait-test", clientSecret: "fixture-only", endpointHosts: [] },
  }, users);
  const login = async (username: string) => {
    const response = await app.inject({ method: "POST", url: "/api/auth/login", payload: { username, password } });
    __jait_capture(0, (response.statusCode));
    __jait_capture(1, (response.cookies[0]));
    return response.cookies[0]!.value;
  };
  return { app, users, owner, teammate, login, close: async () => { await app.close(); sqlite.close(); } };
}
type Fixture = Awaited<ReturnType<typeof openFixture>>;
async function startOidc({ app }: Fixture, session?: string) {
  const res = await app.inject({ method: "POST", headers: postHeaders,
    url: session ? "/api/auth/oidc/link" : "/api/auth/oidc/start",
    cookies: session ? { jait_token: session } : undefined,
    payload: session ? { password } : undefined,
  });
  __jait_capture(2, (res.statusCode));
  const url = new URL(res.json().url);
  __jait_capture(3, (url.searchParams.get("code_challenge_method")));
  __jait_capture(4, (url.searchParams.get("redirect_uri")), (`${origin}/api/auth/oidc/callback`));
  return { url, cookie: res.cookies[0]! };
}
async function useIdentityProvider({ tokenEndpoint = `${issuer}/token` } = {}) {
  const keys = await generateKeyPair("RS256", { extractable: true });
  const untrusted = await generateKeyPair("RS256");
  const jwk = { ...await exportJWK(keys.publicKey), kid: "id-signing", alg: "RS256", use: "sig" };
  let tokenResponse: { challenge: string; token: string } | undefined;
  vi.stubGlobal("fetch", async (input: string, init?: RequestInit) => {
    switch (String(input)) {
      case `${issuer}/.well-known/openid-configuration`:
        return Response.json({ issuer, authorization_endpoint: `${issuer}/authorize`, token_endpoint: tokenEndpoint,
          jwks_uri: `${issuer}/jwks`, response_types_supported: ["code"], id_token_signing_alg_values_supported: ["RS256"],
        });
      case `${issuer}/jwks`:
        return Response.json({ keys: [jwk] });
      case `${issuer}/token`: {
        const body = new URLSearchParams(String(init?.body));
        const challenge = createHash("sha256").update(body.get("code_verifier") ?? "").digest("base64url");
        if (body.get("code") !== "confirmed" || challenge !== tokenResponse?.challenge) {
          return Response.json({ error: "invalid_grant" }, { status: 400 });
        }
        return Response.json({ access_token: "provider-token", token_type: "Bearer", id_token: tokenResponse.token });
      }
      default:
        throw new Error("Unexpected identity provider request");
    }
  });
  return {
    async callback({ app, owner }: Fixture, attempt: Awaited<ReturnType<typeof startOidc>>, session?: string,
      overrides: { state?: string; nonce?: string; untrustedKey?: boolean } = {},
    ) {
      const params = attempt.url.searchParams;
      tokenResponse = {
        challenge: params.get("code_challenge")!,
        token: await new SignJWT({ nonce: overrides.nonce ?? params.get("nonce"), email: `${owner.username}@example.test` })
          .setProtectedHeader({ alg: "RS256", kid: "id-signing" })
          .setIssuer(issuer).setSubject("provider-subject-987").setAudience("jait-test")
          .setIssuedAt().setExpirationTime("5m").sign(overrides.untrustedKey ? untrusted.privateKey : keys.privateKey),
      };
      return app.inject({ method: "GET", url: "/api/auth/oidc/callback",
        query: { state: overrides.state ?? params.get("state")!, code: "confirmed" },
        cookies: { [attempt.cookie.name]: attempt.cookie.value, ...(session ? { jait_token: session } : {}) },
      });
    },
  };
}
/*__jait_scope_open__*/{
const { issuer, label, expected } = { issuer: "https://accounts.google.com", expected: { label: "Google", icon: "google" } };

try {
await (async()=>{

  const fixture = await openFixture({ issuer, label });
  try {
    const response = await fixture.app.inject("/api/auth/methods");
    __jait_capture(5, (response.statusCode));
    __jait_capture(6, (response.json()));
  } finally {
    await fixture.close();
  }

})();

} finally {

}
}

break;
}
case "tailstatic_packages_gateway_src_routes_auth_methods_test_ts_37_1_each1": {

const { default: cookie } = await import((typeof Bun!=="undefined"?Bun.resolveSync("@fastify/cookie", __jait_original_dir):__jait_require.resolve("@fastify/cookie")));
const { default: Fastify } = await import((typeof Bun!=="undefined"?Bun.resolveSync("fastify", __jait_original_dir):__jait_require.resolve("fastify")));
const { exportJWK, generateKeyPair, SignJWT } = await import((typeof Bun!=="undefined"?Bun.resolveSync("jose", __jait_original_dir):__jait_require.resolve("jose")));
const origin = "https://jait.example.test";
const issuer = "https://identity.example.test";
const password = "fixture-account-password";
const postHeaders = { origin };
async function openFixture(provider: { issuer: string; label?: string } = { issuer, label: "Work SSO" }) {
  const { db, sqlite } = await openDatabase(":memory:");
  migrateDatabase(sqlite);
  const users = new UserService(db);
  const owner = users.createUser("workstation-owner", password);
  const teammate = users.createUser("invited-teammate", password);
  const app = Fastify();
  app.register(cookie);
  registerAuthRoutes(app, {
    ...loadConfig(), authOrigin: origin,
    authOidc: { ...provider, clientId: "jait-test", clientSecret: "fixture-only", endpointHosts: [] },
  }, users);
  const login = async (username: string) => {
    const response = await app.inject({ method: "POST", url: "/api/auth/login", payload: { username, password } });
    __jait_capture(0, (response.statusCode));
    __jait_capture(1, (response.cookies[0]));
    return response.cookies[0]!.value;
  };
  return { app, users, owner, teammate, login, close: async () => { await app.close(); sqlite.close(); } };
}
type Fixture = Awaited<ReturnType<typeof openFixture>>;
async function startOidc({ app }: Fixture, session?: string) {
  const res = await app.inject({ method: "POST", headers: postHeaders,
    url: session ? "/api/auth/oidc/link" : "/api/auth/oidc/start",
    cookies: session ? { jait_token: session } : undefined,
    payload: session ? { password } : undefined,
  });
  __jait_capture(2, (res.statusCode));
  const url = new URL(res.json().url);
  __jait_capture(3, (url.searchParams.get("code_challenge_method")));
  __jait_capture(4, (url.searchParams.get("redirect_uri")), (`${origin}/api/auth/oidc/callback`));
  return { url, cookie: res.cookies[0]! };
}
async function useIdentityProvider({ tokenEndpoint = `${issuer}/token` } = {}) {
  const keys = await generateKeyPair("RS256", { extractable: true });
  const untrusted = await generateKeyPair("RS256");
  const jwk = { ...await exportJWK(keys.publicKey), kid: "id-signing", alg: "RS256", use: "sig" };
  let tokenResponse: { challenge: string; token: string } | undefined;
  vi.stubGlobal("fetch", async (input: string, init?: RequestInit) => {
    switch (String(input)) {
      case `${issuer}/.well-known/openid-configuration`:
        return Response.json({ issuer, authorization_endpoint: `${issuer}/authorize`, token_endpoint: tokenEndpoint,
          jwks_uri: `${issuer}/jwks`, response_types_supported: ["code"], id_token_signing_alg_values_supported: ["RS256"],
        });
      case `${issuer}/jwks`:
        return Response.json({ keys: [jwk] });
      case `${issuer}/token`: {
        const body = new URLSearchParams(String(init?.body));
        const challenge = createHash("sha256").update(body.get("code_verifier") ?? "").digest("base64url");
        if (body.get("code") !== "confirmed" || challenge !== tokenResponse?.challenge) {
          return Response.json({ error: "invalid_grant" }, { status: 400 });
        }
        return Response.json({ access_token: "provider-token", token_type: "Bearer", id_token: tokenResponse.token });
      }
      default:
        throw new Error("Unexpected identity provider request");
    }
  });
  return {
    async callback({ app, owner }: Fixture, attempt: Awaited<ReturnType<typeof startOidc>>, session?: string,
      overrides: { state?: string; nonce?: string; untrustedKey?: boolean } = {},
    ) {
      const params = attempt.url.searchParams;
      tokenResponse = {
        challenge: params.get("code_challenge")!,
        token: await new SignJWT({ nonce: overrides.nonce ?? params.get("nonce"), email: `${owner.username}@example.test` })
          .setProtectedHeader({ alg: "RS256", kid: "id-signing" })
          .setIssuer(issuer).setSubject("provider-subject-987").setAudience("jait-test")
          .setIssuedAt().setExpirationTime("5m").sign(overrides.untrustedKey ? untrusted.privateKey : keys.privateKey),
      };
      return app.inject({ method: "GET", url: "/api/auth/oidc/callback",
        query: { state: overrides.state ?? params.get("state")!, code: "confirmed" },
        cookies: { [attempt.cookie.name]: attempt.cookie.value, ...(session ? { jait_token: session } : {}) },
      });
    },
  };
}
/*__jait_scope_open__*/{
const { issuer, label, expected } = { issuer: "https://login.microsoftonline.com/tenant/v2.0", label: "Work account", expected: { label: "Work account", icon: "microsoft" } };

try {
await (async()=>{

  const fixture = await openFixture({ issuer, label });
  try {
    const response = await fixture.app.inject("/api/auth/methods");
    __jait_capture(5, (response.statusCode));
    __jait_capture(6, (response.json()));
  } finally {
    await fixture.close();
  }

})();

} finally {

}
}

break;
}
case "tailstatic_packages_gateway_src_routes_auth_methods_test_ts_37_1_each2": {

const { default: cookie } = await import((typeof Bun!=="undefined"?Bun.resolveSync("@fastify/cookie", __jait_original_dir):__jait_require.resolve("@fastify/cookie")));
const { default: Fastify } = await import((typeof Bun!=="undefined"?Bun.resolveSync("fastify", __jait_original_dir):__jait_require.resolve("fastify")));
const { exportJWK, generateKeyPair, SignJWT } = await import((typeof Bun!=="undefined"?Bun.resolveSync("jose", __jait_original_dir):__jait_require.resolve("jose")));
const origin = "https://jait.example.test";
const issuer = "https://identity.example.test";
const password = "fixture-account-password";
const postHeaders = { origin };
async function openFixture(provider: { issuer: string; label?: string } = { issuer, label: "Work SSO" }) {
  const { db, sqlite } = await openDatabase(":memory:");
  migrateDatabase(sqlite);
  const users = new UserService(db);
  const owner = users.createUser("workstation-owner", password);
  const teammate = users.createUser("invited-teammate", password);
  const app = Fastify();
  app.register(cookie);
  registerAuthRoutes(app, {
    ...loadConfig(), authOrigin: origin,
    authOidc: { ...provider, clientId: "jait-test", clientSecret: "fixture-only", endpointHosts: [] },
  }, users);
  const login = async (username: string) => {
    const response = await app.inject({ method: "POST", url: "/api/auth/login", payload: { username, password } });
    __jait_capture(0, (response.statusCode));
    __jait_capture(1, (response.cookies[0]));
    return response.cookies[0]!.value;
  };
  return { app, users, owner, teammate, login, close: async () => { await app.close(); sqlite.close(); } };
}
type Fixture = Awaited<ReturnType<typeof openFixture>>;
async function startOidc({ app }: Fixture, session?: string) {
  const res = await app.inject({ method: "POST", headers: postHeaders,
    url: session ? "/api/auth/oidc/link" : "/api/auth/oidc/start",
    cookies: session ? { jait_token: session } : undefined,
    payload: session ? { password } : undefined,
  });
  __jait_capture(2, (res.statusCode));
  const url = new URL(res.json().url);
  __jait_capture(3, (url.searchParams.get("code_challenge_method")));
  __jait_capture(4, (url.searchParams.get("redirect_uri")), (`${origin}/api/auth/oidc/callback`));
  return { url, cookie: res.cookies[0]! };
}
async function useIdentityProvider({ tokenEndpoint = `${issuer}/token` } = {}) {
  const keys = await generateKeyPair("RS256", { extractable: true });
  const untrusted = await generateKeyPair("RS256");
  const jwk = { ...await exportJWK(keys.publicKey), kid: "id-signing", alg: "RS256", use: "sig" };
  let tokenResponse: { challenge: string; token: string } | undefined;
  vi.stubGlobal("fetch", async (input: string, init?: RequestInit) => {
    switch (String(input)) {
      case `${issuer}/.well-known/openid-configuration`:
        return Response.json({ issuer, authorization_endpoint: `${issuer}/authorize`, token_endpoint: tokenEndpoint,
          jwks_uri: `${issuer}/jwks`, response_types_supported: ["code"], id_token_signing_alg_values_supported: ["RS256"],
        });
      case `${issuer}/jwks`:
        return Response.json({ keys: [jwk] });
      case `${issuer}/token`: {
        const body = new URLSearchParams(String(init?.body));
        const challenge = createHash("sha256").update(body.get("code_verifier") ?? "").digest("base64url");
        if (body.get("code") !== "confirmed" || challenge !== tokenResponse?.challenge) {
          return Response.json({ error: "invalid_grant" }, { status: 400 });
        }
        return Response.json({ access_token: "provider-token", token_type: "Bearer", id_token: tokenResponse.token });
      }
      default:
        throw new Error("Unexpected identity provider request");
    }
  });
  return {
    async callback({ app, owner }: Fixture, attempt: Awaited<ReturnType<typeof startOidc>>, session?: string,
      overrides: { state?: string; nonce?: string; untrustedKey?: boolean } = {},
    ) {
      const params = attempt.url.searchParams;
      tokenResponse = {
        challenge: params.get("code_challenge")!,
        token: await new SignJWT({ nonce: overrides.nonce ?? params.get("nonce"), email: `${owner.username}@example.test` })
          .setProtectedHeader({ alg: "RS256", kid: "id-signing" })
          .setIssuer(issuer).setSubject("provider-subject-987").setAudience("jait-test")
          .setIssuedAt().setExpirationTime("5m").sign(overrides.untrustedKey ? untrusted.privateKey : keys.privateKey),
      };
      return app.inject({ method: "GET", url: "/api/auth/oidc/callback",
        query: { state: overrides.state ?? params.get("state")!, code: "confirmed" },
        cookies: { [attempt.cookie.name]: attempt.cookie.value, ...(session ? { jait_token: session } : {}) },
      });
    },
  };
}
const __jait_variant_0 = { issuer, label: "GitHub", expected: { label: "GitHub", icon: "github" } };
/*__jait_scope_open__*/{
const { issuer, label, expected } = __jait_variant_0;

try {
await (async()=>{

  const fixture = await openFixture({ issuer, label });
  try {
    const response = await fixture.app.inject("/api/auth/methods");
    __jait_capture(5, (response.statusCode));
    __jait_capture(6, (response.json()));
  } finally {
    await fixture.close();
  }

})();

} finally {

}
}

break;
}
case "tailstatic_packages_gateway_src_routes_auth_methods_test_ts_37_1_each3": {

const { default: cookie } = await import((typeof Bun!=="undefined"?Bun.resolveSync("@fastify/cookie", __jait_original_dir):__jait_require.resolve("@fastify/cookie")));
const { default: Fastify } = await import((typeof Bun!=="undefined"?Bun.resolveSync("fastify", __jait_original_dir):__jait_require.resolve("fastify")));
const { exportJWK, generateKeyPair, SignJWT } = await import((typeof Bun!=="undefined"?Bun.resolveSync("jose", __jait_original_dir):__jait_require.resolve("jose")));
const origin = "https://jait.example.test";
const issuer = "https://identity.example.test";
const password = "fixture-account-password";
const postHeaders = { origin };
async function openFixture(provider: { issuer: string; label?: string } = { issuer, label: "Work SSO" }) {
  const { db, sqlite } = await openDatabase(":memory:");
  migrateDatabase(sqlite);
  const users = new UserService(db);
  const owner = users.createUser("workstation-owner", password);
  const teammate = users.createUser("invited-teammate", password);
  const app = Fastify();
  app.register(cookie);
  registerAuthRoutes(app, {
    ...loadConfig(), authOrigin: origin,
    authOidc: { ...provider, clientId: "jait-test", clientSecret: "fixture-only", endpointHosts: [] },
  }, users);
  const login = async (username: string) => {
    const response = await app.inject({ method: "POST", url: "/api/auth/login", payload: { username, password } });
    __jait_capture(0, (response.statusCode));
    __jait_capture(1, (response.cookies[0]));
    return response.cookies[0]!.value;
  };
  return { app, users, owner, teammate, login, close: async () => { await app.close(); sqlite.close(); } };
}
type Fixture = Awaited<ReturnType<typeof openFixture>>;
async function startOidc({ app }: Fixture, session?: string) {
  const res = await app.inject({ method: "POST", headers: postHeaders,
    url: session ? "/api/auth/oidc/link" : "/api/auth/oidc/start",
    cookies: session ? { jait_token: session } : undefined,
    payload: session ? { password } : undefined,
  });
  __jait_capture(2, (res.statusCode));
  const url = new URL(res.json().url);
  __jait_capture(3, (url.searchParams.get("code_challenge_method")));
  __jait_capture(4, (url.searchParams.get("redirect_uri")), (`${origin}/api/auth/oidc/callback`));
  return { url, cookie: res.cookies[0]! };
}
async function useIdentityProvider({ tokenEndpoint = `${issuer}/token` } = {}) {
  const keys = await generateKeyPair("RS256", { extractable: true });
  const untrusted = await generateKeyPair("RS256");
  const jwk = { ...await exportJWK(keys.publicKey), kid: "id-signing", alg: "RS256", use: "sig" };
  let tokenResponse: { challenge: string; token: string } | undefined;
  vi.stubGlobal("fetch", async (input: string, init?: RequestInit) => {
    switch (String(input)) {
      case `${issuer}/.well-known/openid-configuration`:
        return Response.json({ issuer, authorization_endpoint: `${issuer}/authorize`, token_endpoint: tokenEndpoint,
          jwks_uri: `${issuer}/jwks`, response_types_supported: ["code"], id_token_signing_alg_values_supported: ["RS256"],
        });
      case `${issuer}/jwks`:
        return Response.json({ keys: [jwk] });
      case `${issuer}/token`: {
        const body = new URLSearchParams(String(init?.body));
        const challenge = createHash("sha256").update(body.get("code_verifier") ?? "").digest("base64url");
        if (body.get("code") !== "confirmed" || challenge !== tokenResponse?.challenge) {
          return Response.json({ error: "invalid_grant" }, { status: 400 });
        }
        return Response.json({ access_token: "provider-token", token_type: "Bearer", id_token: tokenResponse.token });
      }
      default:
        throw new Error("Unexpected identity provider request");
    }
  });
  return {
    async callback({ app, owner }: Fixture, attempt: Awaited<ReturnType<typeof startOidc>>, session?: string,
      overrides: { state?: string; nonce?: string; untrustedKey?: boolean } = {},
    ) {
      const params = attempt.url.searchParams;
      tokenResponse = {
        challenge: params.get("code_challenge")!,
        token: await new SignJWT({ nonce: overrides.nonce ?? params.get("nonce"), email: `${owner.username}@example.test` })
          .setProtectedHeader({ alg: "RS256", kid: "id-signing" })
          .setIssuer(issuer).setSubject("provider-subject-987").setAudience("jait-test")
          .setIssuedAt().setExpirationTime("5m").sign(overrides.untrustedKey ? untrusted.privateKey : keys.privateKey),
      };
      return app.inject({ method: "GET", url: "/api/auth/oidc/callback",
        query: { state: overrides.state ?? params.get("state")!, code: "confirmed" },
        cookies: { [attempt.cookie.name]: attempt.cookie.value, ...(session ? { jait_token: session } : {}) },
      });
    },
  };
}
/*__jait_scope_open__*/{
const { issuer, label, expected } = { issuer: "https://example.okta.com/oauth2/default", expected: { label: "Okta", icon: "okta" } };

try {
await (async()=>{

  const fixture = await openFixture({ issuer, label });
  try {
    const response = await fixture.app.inject("/api/auth/methods");
    __jait_capture(5, (response.statusCode));
    __jait_capture(6, (response.json()));
  } finally {
    await fixture.close();
  }

})();

} finally {

}
}

break;
}
case "tailstatic_packages_gateway_src_routes_auth_methods_test_ts_37_1_each4": {

const { default: cookie } = await import((typeof Bun!=="undefined"?Bun.resolveSync("@fastify/cookie", __jait_original_dir):__jait_require.resolve("@fastify/cookie")));
const { default: Fastify } = await import((typeof Bun!=="undefined"?Bun.resolveSync("fastify", __jait_original_dir):__jait_require.resolve("fastify")));
const { exportJWK, generateKeyPair, SignJWT } = await import((typeof Bun!=="undefined"?Bun.resolveSync("jose", __jait_original_dir):__jait_require.resolve("jose")));
const origin = "https://jait.example.test";
const issuer = "https://identity.example.test";
const password = "fixture-account-password";
const postHeaders = { origin };
async function openFixture(provider: { issuer: string; label?: string } = { issuer, label: "Work SSO" }) {
  const { db, sqlite } = await openDatabase(":memory:");
  migrateDatabase(sqlite);
  const users = new UserService(db);
  const owner = users.createUser("workstation-owner", password);
  const teammate = users.createUser("invited-teammate", password);
  const app = Fastify();
  app.register(cookie);
  registerAuthRoutes(app, {
    ...loadConfig(), authOrigin: origin,
    authOidc: { ...provider, clientId: "jait-test", clientSecret: "fixture-only", endpointHosts: [] },
  }, users);
  const login = async (username: string) => {
    const response = await app.inject({ method: "POST", url: "/api/auth/login", payload: { username, password } });
    __jait_capture(0, (response.statusCode));
    __jait_capture(1, (response.cookies[0]));
    return response.cookies[0]!.value;
  };
  return { app, users, owner, teammate, login, close: async () => { await app.close(); sqlite.close(); } };
}
type Fixture = Awaited<ReturnType<typeof openFixture>>;
async function startOidc({ app }: Fixture, session?: string) {
  const res = await app.inject({ method: "POST", headers: postHeaders,
    url: session ? "/api/auth/oidc/link" : "/api/auth/oidc/start",
    cookies: session ? { jait_token: session } : undefined,
    payload: session ? { password } : undefined,
  });
  __jait_capture(2, (res.statusCode));
  const url = new URL(res.json().url);
  __jait_capture(3, (url.searchParams.get("code_challenge_method")));
  __jait_capture(4, (url.searchParams.get("redirect_uri")), (`${origin}/api/auth/oidc/callback`));
  return { url, cookie: res.cookies[0]! };
}
async function useIdentityProvider({ tokenEndpoint = `${issuer}/token` } = {}) {
  const keys = await generateKeyPair("RS256", { extractable: true });
  const untrusted = await generateKeyPair("RS256");
  const jwk = { ...await exportJWK(keys.publicKey), kid: "id-signing", alg: "RS256", use: "sig" };
  let tokenResponse: { challenge: string; token: string } | undefined;
  vi.stubGlobal("fetch", async (input: string, init?: RequestInit) => {
    switch (String(input)) {
      case `${issuer}/.well-known/openid-configuration`:
        return Response.json({ issuer, authorization_endpoint: `${issuer}/authorize`, token_endpoint: tokenEndpoint,
          jwks_uri: `${issuer}/jwks`, response_types_supported: ["code"], id_token_signing_alg_values_supported: ["RS256"],
        });
      case `${issuer}/jwks`:
        return Response.json({ keys: [jwk] });
      case `${issuer}/token`: {
        const body = new URLSearchParams(String(init?.body));
        const challenge = createHash("sha256").update(body.get("code_verifier") ?? "").digest("base64url");
        if (body.get("code") !== "confirmed" || challenge !== tokenResponse?.challenge) {
          return Response.json({ error: "invalid_grant" }, { status: 400 });
        }
        return Response.json({ access_token: "provider-token", token_type: "Bearer", id_token: tokenResponse.token });
      }
      default:
        throw new Error("Unexpected identity provider request");
    }
  });
  return {
    async callback({ app, owner }: Fixture, attempt: Awaited<ReturnType<typeof startOidc>>, session?: string,
      overrides: { state?: string; nonce?: string; untrustedKey?: boolean } = {},
    ) {
      const params = attempt.url.searchParams;
      tokenResponse = {
        challenge: params.get("code_challenge")!,
        token: await new SignJWT({ nonce: overrides.nonce ?? params.get("nonce"), email: `${owner.username}@example.test` })
          .setProtectedHeader({ alg: "RS256", kid: "id-signing" })
          .setIssuer(issuer).setSubject("provider-subject-987").setAudience("jait-test")
          .setIssuedAt().setExpirationTime("5m").sign(overrides.untrustedKey ? untrusted.privateKey : keys.privateKey),
      };
      return app.inject({ method: "GET", url: "/api/auth/oidc/callback",
        query: { state: overrides.state ?? params.get("state")!, code: "confirmed" },
        cookies: { [attempt.cookie.name]: attempt.cookie.value, ...(session ? { jait_token: session } : {}) },
      });
    },
  };
}
/*__jait_scope_open__*/{
const { issuer, label, expected } = { issuer: "https://accounts.google.com.example.test", expected: { label: "Single sign-on", icon: null } };

try {
await (async()=>{

  const fixture = await openFixture({ issuer, label });
  try {
    const response = await fixture.app.inject("/api/auth/methods");
    __jait_capture(5, (response.statusCode));
    __jait_capture(6, (response.json()));
  } finally {
    await fixture.close();
  }

})();

} finally {

}
}

break;
}
case "tailstatic_packages_gateway_src_routes_auth_methods_test_ts_59_3": {

const { default: cookie } = await import((typeof Bun!=="undefined"?Bun.resolveSync("@fastify/cookie", __jait_original_dir):__jait_require.resolve("@fastify/cookie")));
const { default: Fastify } = await import((typeof Bun!=="undefined"?Bun.resolveSync("fastify", __jait_original_dir):__jait_require.resolve("fastify")));
const { exportJWK, generateKeyPair, SignJWT } = await import((typeof Bun!=="undefined"?Bun.resolveSync("jose", __jait_original_dir):__jait_require.resolve("jose")));
const origin = "https://jait.example.test";
const issuer = "https://identity.example.test";
const password = "fixture-account-password";
const postHeaders = { origin };
async function openFixture(provider: { issuer: string; label?: string } = { issuer, label: "Work SSO" }) {
  const { db, sqlite } = await openDatabase(":memory:");
  migrateDatabase(sqlite);
  const users = new UserService(db);
  const owner = users.createUser("workstation-owner", password);
  const teammate = users.createUser("invited-teammate", password);
  const app = Fastify();
  app.register(cookie);
  registerAuthRoutes(app, {
    ...loadConfig(), authOrigin: origin,
    authOidc: { ...provider, clientId: "jait-test", clientSecret: "fixture-only", endpointHosts: [] },
  }, users);
  const login = async (username: string) => {
    const response = await app.inject({ method: "POST", url: "/api/auth/login", payload: { username, password } });
    __jait_capture(0, (response.statusCode));
    __jait_capture(1, (response.cookies[0]));
    return response.cookies[0]!.value;
  };
  return { app, users, owner, teammate, login, close: async () => { await app.close(); sqlite.close(); } };
}
type Fixture = Awaited<ReturnType<typeof openFixture>>;
async function startOidc({ app }: Fixture, session?: string) {
  const res = await app.inject({ method: "POST", headers: postHeaders,
    url: session ? "/api/auth/oidc/link" : "/api/auth/oidc/start",
    cookies: session ? { jait_token: session } : undefined,
    payload: session ? { password } : undefined,
  });
  __jait_capture(2, (res.statusCode));
  const url = new URL(res.json().url);
  __jait_capture(3, (url.searchParams.get("code_challenge_method")));
  __jait_capture(4, (url.searchParams.get("redirect_uri")), (`${origin}/api/auth/oidc/callback`));
  return { url, cookie: res.cookies[0]! };
}
async function useIdentityProvider({ tokenEndpoint = `${issuer}/token` } = {}) {
  const keys = await generateKeyPair("RS256", { extractable: true });
  const untrusted = await generateKeyPair("RS256");
  const jwk = { ...await exportJWK(keys.publicKey), kid: "id-signing", alg: "RS256", use: "sig" };
  let tokenResponse: { challenge: string; token: string } | undefined;
  vi.stubGlobal("fetch", async (input: string, init?: RequestInit) => {
    switch (String(input)) {
      case `${issuer}/.well-known/openid-configuration`:
        return Response.json({ issuer, authorization_endpoint: `${issuer}/authorize`, token_endpoint: tokenEndpoint,
          jwks_uri: `${issuer}/jwks`, response_types_supported: ["code"], id_token_signing_alg_values_supported: ["RS256"],
        });
      case `${issuer}/jwks`:
        return Response.json({ keys: [jwk] });
      case `${issuer}/token`: {
        const body = new URLSearchParams(String(init?.body));
        const challenge = createHash("sha256").update(body.get("code_verifier") ?? "").digest("base64url");
        if (body.get("code") !== "confirmed" || challenge !== tokenResponse?.challenge) {
          return Response.json({ error: "invalid_grant" }, { status: 400 });
        }
        return Response.json({ access_token: "provider-token", token_type: "Bearer", id_token: tokenResponse.token });
      }
      default:
        throw new Error("Unexpected identity provider request");
    }
  });
  return {
    async callback({ app, owner }: Fixture, attempt: Awaited<ReturnType<typeof startOidc>>, session?: string,
      overrides: { state?: string; nonce?: string; untrustedKey?: boolean } = {},
    ) {
      const params = attempt.url.searchParams;
      tokenResponse = {
        challenge: params.get("code_challenge")!,
        token: await new SignJWT({ nonce: overrides.nonce ?? params.get("nonce"), email: `${owner.username}@example.test` })
          .setProtectedHeader({ alg: "RS256", kid: "id-signing" })
          .setIssuer(issuer).setSubject("provider-subject-987").setAudience("jait-test")
          .setIssuedAt().setExpirationTime("5m").sign(overrides.untrustedKey ? untrusted.privateKey : keys.privateKey),
      };
      return app.inject({ method: "GET", url: "/api/auth/oidc/callback",
        query: { state: overrides.state ?? params.get("state")!, code: "confirmed" },
        cookies: { [attempt.cookie.name]: attempt.cookie.value, ...(session ? { jait_token: session } : {}) },
      });
    },
  };
}
/*__jait_scope_open__*/{
let fixture: Awaited<ReturnType<typeof openFixture>>;
const __jait_hook_2711 = async () => { fixture = await openFixture(); };
const __jait_hook_2773 = async () => { vi.unstubAllGlobals(); await fixture.close(); };
await __jait_hook_2711();
try {
await (async()=>{

    const { app, owner, login } = fixture;
    const url = "/api/auth/passkeys/register/options";
    const session = await login(owner.username);
    const headers = { origin, cookie: `jait_token=${session}` };
    __jait_capture(5, ((await app.inject({ method: "POST", url, headers: postHeaders, payload: { password } })).statusCode));
    __jait_capture(6, ((await app.inject({ method: "POST", url, headers: { ...headers, origin: issuer }, payload: { password } })).statusCode));
    __jait_capture(7, ((await app.inject({ method: "POST", url, headers, payload: { password: "wrong password" } })).statusCode));
    const result = await app.inject({ method: "POST", url, headers, payload: { password } });
    __jait_capture(8, (result.statusCode));
    __jait_capture(9, (result.json()), ({
      rp: { id: "jait.example.test" }, user: { id: Buffer.from(owner.id).toString("base64url") },
      authenticatorSelection: { residentKey: "required", userVerification: "required" },
    }));
    __jait_capture(10, (result.cookies[0]));
  
})();

} finally {
await __jait_hook_2773();
}
}

break;
}
case "tailstatic_packages_gateway_src_routes_auth_methods_test_ts_76_3": {

const { default: cookie } = await import((typeof Bun!=="undefined"?Bun.resolveSync("@fastify/cookie", __jait_original_dir):__jait_require.resolve("@fastify/cookie")));
const { default: Fastify } = await import((typeof Bun!=="undefined"?Bun.resolveSync("fastify", __jait_original_dir):__jait_require.resolve("fastify")));
const { exportJWK, generateKeyPair, SignJWT } = await import((typeof Bun!=="undefined"?Bun.resolveSync("jose", __jait_original_dir):__jait_require.resolve("jose")));
const origin = "https://jait.example.test";
const issuer = "https://identity.example.test";
const password = "fixture-account-password";
const postHeaders = { origin };
async function openFixture(provider: { issuer: string; label?: string } = { issuer, label: "Work SSO" }) {
  const { db, sqlite } = await openDatabase(":memory:");
  migrateDatabase(sqlite);
  const users = new UserService(db);
  const owner = users.createUser("workstation-owner", password);
  const teammate = users.createUser("invited-teammate", password);
  const app = Fastify();
  app.register(cookie);
  registerAuthRoutes(app, {
    ...loadConfig(), authOrigin: origin,
    authOidc: { ...provider, clientId: "jait-test", clientSecret: "fixture-only", endpointHosts: [] },
  }, users);
  const login = async (username: string) => {
    const response = await app.inject({ method: "POST", url: "/api/auth/login", payload: { username, password } });
    __jait_capture(0, (response.statusCode));
    __jait_capture(1, (response.cookies[0]));
    return response.cookies[0]!.value;
  };
  return { app, users, owner, teammate, login, close: async () => { await app.close(); sqlite.close(); } };
}
type Fixture = Awaited<ReturnType<typeof openFixture>>;
async function startOidc({ app }: Fixture, session?: string) {
  const res = await app.inject({ method: "POST", headers: postHeaders,
    url: session ? "/api/auth/oidc/link" : "/api/auth/oidc/start",
    cookies: session ? { jait_token: session } : undefined,
    payload: session ? { password } : undefined,
  });
  __jait_capture(2, (res.statusCode));
  const url = new URL(res.json().url);
  __jait_capture(3, (url.searchParams.get("code_challenge_method")));
  __jait_capture(4, (url.searchParams.get("redirect_uri")), (`${origin}/api/auth/oidc/callback`));
  return { url, cookie: res.cookies[0]! };
}
async function useIdentityProvider({ tokenEndpoint = `${issuer}/token` } = {}) {
  const keys = await generateKeyPair("RS256", { extractable: true });
  const untrusted = await generateKeyPair("RS256");
  const jwk = { ...await exportJWK(keys.publicKey), kid: "id-signing", alg: "RS256", use: "sig" };
  let tokenResponse: { challenge: string; token: string } | undefined;
  vi.stubGlobal("fetch", async (input: string, init?: RequestInit) => {
    switch (String(input)) {
      case `${issuer}/.well-known/openid-configuration`:
        return Response.json({ issuer, authorization_endpoint: `${issuer}/authorize`, token_endpoint: tokenEndpoint,
          jwks_uri: `${issuer}/jwks`, response_types_supported: ["code"], id_token_signing_alg_values_supported: ["RS256"],
        });
      case `${issuer}/jwks`:
        return Response.json({ keys: [jwk] });
      case `${issuer}/token`: {
        const body = new URLSearchParams(String(init?.body));
        const challenge = createHash("sha256").update(body.get("code_verifier") ?? "").digest("base64url");
        if (body.get("code") !== "confirmed" || challenge !== tokenResponse?.challenge) {
          return Response.json({ error: "invalid_grant" }, { status: 400 });
        }
        return Response.json({ access_token: "provider-token", token_type: "Bearer", id_token: tokenResponse.token });
      }
      default:
        throw new Error("Unexpected identity provider request");
    }
  });
  return {
    async callback({ app, owner }: Fixture, attempt: Awaited<ReturnType<typeof startOidc>>, session?: string,
      overrides: { state?: string; nonce?: string; untrustedKey?: boolean } = {},
    ) {
      const params = attempt.url.searchParams;
      tokenResponse = {
        challenge: params.get("code_challenge")!,
        token: await new SignJWT({ nonce: overrides.nonce ?? params.get("nonce"), email: `${owner.username}@example.test` })
          .setProtectedHeader({ alg: "RS256", kid: "id-signing" })
          .setIssuer(issuer).setSubject("provider-subject-987").setAudience("jait-test")
          .setIssuedAt().setExpirationTime("5m").sign(overrides.untrustedKey ? untrusted.privateKey : keys.privateKey),
      };
      return app.inject({ method: "GET", url: "/api/auth/oidc/callback",
        query: { state: overrides.state ?? params.get("state")!, code: "confirmed" },
        cookies: { [attempt.cookie.name]: attempt.cookie.value, ...(session ? { jait_token: session } : {}) },
      });
    },
  };
}
/*__jait_scope_open__*/{
let fixture: Awaited<ReturnType<typeof openFixture>>;
const __jait_hook_2711 = async () => { fixture = await openFixture(); };
const __jait_hook_2773 = async () => { vi.unstubAllGlobals(); await fixture.close(); };
await __jait_hook_2711();
try {
await (async()=>{

    const { app, users, owner, teammate, login } = fixture;
    for (const [id, userId] of [["owner-key", owner.id], ["other-key", teammate.id]] as const) {
      __jait_capture(5, (users.addPasskey({
        id, userId, publicKey: "fixture-key", counter: 7, label: "Security key",
        createdAt: "2026-01-02T03:04:05.000Z",
      })));
    }
    const session = await login(owner.username);
    const remove = (id: string, headers: Record<string, string>, suppliedPassword = password) =>
      app.inject({ method: "DELETE", url: `/api/auth/passkeys/${id}`, headers, payload: { password: suppliedPassword } });
    const sessionHeaders = { origin, cookie: `jait_token=${session}` };
    const unauthenticated = await remove("owner-key", { origin });
    __jait_capture(6, (unauthenticated.statusCode));
    __jait_capture(7, (unauthenticated.json()));
    for (const headers of [{ cookie: sessionHeaders.cookie }, { ...sessionHeaders, origin: issuer }]) {
      const denied = await remove("owner-key", headers);
      __jait_capture(8, (denied.statusCode));
      __jait_capture(9, (denied.headers["cache-control"]));
      __jait_capture(10, (denied.json()));
    }
    const wrongPassword = await remove("owner-key", sessionHeaders, "wrong password");
    __jait_capture(11, (wrongPassword.statusCode));
    __jait_capture(12, (wrongPassword.json()));
    for (const [id, status] of [["other-key", 404], ["owner-key", 204], ["owner-key", 404]] as const) {
      const result = await remove(id, sessionHeaders);
      __jait_capture(13, (result.statusCode), (status));
      __jait_capture(14, (result.headers["cache-control"]));
      if (status === 204) __jait_capture(15, (result.body));
      else __jait_capture(16, (result.json()));
    }
    __jait_capture(17, (users.listPasskeys(owner.id)));
    __jait_capture(18, (users.listPasskeys(teammate.id).map(({ id }) => id)));
  
})();

} finally {
await __jait_hook_2773();
}
}

break;
}
case "tailstatic_packages_gateway_src_routes_auth_methods_test_ts_111_3": {

const { default: cookie } = await import((typeof Bun!=="undefined"?Bun.resolveSync("@fastify/cookie", __jait_original_dir):__jait_require.resolve("@fastify/cookie")));
const { default: Fastify } = await import((typeof Bun!=="undefined"?Bun.resolveSync("fastify", __jait_original_dir):__jait_require.resolve("fastify")));
const { exportJWK, generateKeyPair, SignJWT } = await import((typeof Bun!=="undefined"?Bun.resolveSync("jose", __jait_original_dir):__jait_require.resolve("jose")));
const origin = "https://jait.example.test";
const issuer = "https://identity.example.test";
const password = "fixture-account-password";
const postHeaders = { origin };
async function openFixture(provider: { issuer: string; label?: string } = { issuer, label: "Work SSO" }) {
  const { db, sqlite } = await openDatabase(":memory:");
  migrateDatabase(sqlite);
  const users = new UserService(db);
  const owner = users.createUser("workstation-owner", password);
  const teammate = users.createUser("invited-teammate", password);
  const app = Fastify();
  app.register(cookie);
  registerAuthRoutes(app, {
    ...loadConfig(), authOrigin: origin,
    authOidc: { ...provider, clientId: "jait-test", clientSecret: "fixture-only", endpointHosts: [] },
  }, users);
  const login = async (username: string) => {
    const response = await app.inject({ method: "POST", url: "/api/auth/login", payload: { username, password } });
    __jait_capture(0, (response.statusCode));
    __jait_capture(1, (response.cookies[0]));
    return response.cookies[0]!.value;
  };
  return { app, users, owner, teammate, login, close: async () => { await app.close(); sqlite.close(); } };
}
type Fixture = Awaited<ReturnType<typeof openFixture>>;
async function startOidc({ app }: Fixture, session?: string) {
  const res = await app.inject({ method: "POST", headers: postHeaders,
    url: session ? "/api/auth/oidc/link" : "/api/auth/oidc/start",
    cookies: session ? { jait_token: session } : undefined,
    payload: session ? { password } : undefined,
  });
  __jait_capture(2, (res.statusCode));
  const url = new URL(res.json().url);
  __jait_capture(3, (url.searchParams.get("code_challenge_method")));
  __jait_capture(4, (url.searchParams.get("redirect_uri")), (`${origin}/api/auth/oidc/callback`));
  return { url, cookie: res.cookies[0]! };
}
async function useIdentityProvider({ tokenEndpoint = `${issuer}/token` } = {}) {
  const keys = await generateKeyPair("RS256", { extractable: true });
  const untrusted = await generateKeyPair("RS256");
  const jwk = { ...await exportJWK(keys.publicKey), kid: "id-signing", alg: "RS256", use: "sig" };
  let tokenResponse: { challenge: string; token: string } | undefined;
  vi.stubGlobal("fetch", async (input: string, init?: RequestInit) => {
    switch (String(input)) {
      case `${issuer}/.well-known/openid-configuration`:
        return Response.json({ issuer, authorization_endpoint: `${issuer}/authorize`, token_endpoint: tokenEndpoint,
          jwks_uri: `${issuer}/jwks`, response_types_supported: ["code"], id_token_signing_alg_values_supported: ["RS256"],
        });
      case `${issuer}/jwks`:
        return Response.json({ keys: [jwk] });
      case `${issuer}/token`: {
        const body = new URLSearchParams(String(init?.body));
        const challenge = createHash("sha256").update(body.get("code_verifier") ?? "").digest("base64url");
        if (body.get("code") !== "confirmed" || challenge !== tokenResponse?.challenge) {
          return Response.json({ error: "invalid_grant" }, { status: 400 });
        }
        return Response.json({ access_token: "provider-token", token_type: "Bearer", id_token: tokenResponse.token });
      }
      default:
        throw new Error("Unexpected identity provider request");
    }
  });
  return {
    async callback({ app, owner }: Fixture, attempt: Awaited<ReturnType<typeof startOidc>>, session?: string,
      overrides: { state?: string; nonce?: string; untrustedKey?: boolean } = {},
    ) {
      const params = attempt.url.searchParams;
      tokenResponse = {
        challenge: params.get("code_challenge")!,
        token: await new SignJWT({ nonce: overrides.nonce ?? params.get("nonce"), email: `${owner.username}@example.test` })
          .setProtectedHeader({ alg: "RS256", kid: "id-signing" })
          .setIssuer(issuer).setSubject("provider-subject-987").setAudience("jait-test")
          .setIssuedAt().setExpirationTime("5m").sign(overrides.untrustedKey ? untrusted.privateKey : keys.privateKey),
      };
      return app.inject({ method: "GET", url: "/api/auth/oidc/callback",
        query: { state: overrides.state ?? params.get("state")!, code: "confirmed" },
        cookies: { [attempt.cookie.name]: attempt.cookie.value, ...(session ? { jait_token: session } : {}) },
      });
    },
  };
}
/*__jait_scope_open__*/{
let fixture: Awaited<ReturnType<typeof openFixture>>;
const __jait_hook_2711 = async () => { fixture = await openFixture(); };
const __jait_hook_2773 = async () => { vi.unstubAllGlobals(); await fixture.close(); };
await __jait_hook_2711();
try {
await (async()=>{

    const { app, owner, login } = fixture;
    const session = await login(owner.username);
    const options = await app.inject({ method: "POST", url: "/api/auth/passkeys/register/options",
      headers: { origin }, cookies: { jait_token: session }, payload: { password },
    });
    const challenge = options.cookies[0]!;
    const verify = () => app.inject({ method: "POST", url: "/api/auth/passkeys/register/verify",
      headers: { origin }, cookies: { jait_token: session, [challenge.name]: challenge.value }, payload: {},
    });
    __jait_capture(5, ((await verify()).json()));
    __jait_capture(6, ((await verify()).json()));
  
})();

} finally {
await __jait_hook_2773();
}
}

break;
}
case "tailstatic_packages_gateway_src_routes_auth_methods_test_ts_125_3": {

const { default: cookie } = await import((typeof Bun!=="undefined"?Bun.resolveSync("@fastify/cookie", __jait_original_dir):__jait_require.resolve("@fastify/cookie")));
const { default: Fastify } = await import((typeof Bun!=="undefined"?Bun.resolveSync("fastify", __jait_original_dir):__jait_require.resolve("fastify")));
const { exportJWK, generateKeyPair, SignJWT } = await import((typeof Bun!=="undefined"?Bun.resolveSync("jose", __jait_original_dir):__jait_require.resolve("jose")));
const origin = "https://jait.example.test";
const issuer = "https://identity.example.test";
const password = "fixture-account-password";
const postHeaders = { origin };
async function openFixture(provider: { issuer: string; label?: string } = { issuer, label: "Work SSO" }) {
  const { db, sqlite } = await openDatabase(":memory:");
  migrateDatabase(sqlite);
  const users = new UserService(db);
  const owner = users.createUser("workstation-owner", password);
  const teammate = users.createUser("invited-teammate", password);
  const app = Fastify();
  app.register(cookie);
  registerAuthRoutes(app, {
    ...loadConfig(), authOrigin: origin,
    authOidc: { ...provider, clientId: "jait-test", clientSecret: "fixture-only", endpointHosts: [] },
  }, users);
  const login = async (username: string) => {
    const response = await app.inject({ method: "POST", url: "/api/auth/login", payload: { username, password } });
    __jait_capture(0, (response.statusCode));
    __jait_capture(1, (response.cookies[0]));
    return response.cookies[0]!.value;
  };
  return { app, users, owner, teammate, login, close: async () => { await app.close(); sqlite.close(); } };
}
type Fixture = Awaited<ReturnType<typeof openFixture>>;
async function startOidc({ app }: Fixture, session?: string) {
  const res = await app.inject({ method: "POST", headers: postHeaders,
    url: session ? "/api/auth/oidc/link" : "/api/auth/oidc/start",
    cookies: session ? { jait_token: session } : undefined,
    payload: session ? { password } : undefined,
  });
  __jait_capture(2, (res.statusCode));
  const url = new URL(res.json().url);
  __jait_capture(3, (url.searchParams.get("code_challenge_method")));
  __jait_capture(4, (url.searchParams.get("redirect_uri")), (`${origin}/api/auth/oidc/callback`));
  return { url, cookie: res.cookies[0]! };
}
async function useIdentityProvider({ tokenEndpoint = `${issuer}/token` } = {}) {
  const keys = await generateKeyPair("RS256", { extractable: true });
  const untrusted = await generateKeyPair("RS256");
  const jwk = { ...await exportJWK(keys.publicKey), kid: "id-signing", alg: "RS256", use: "sig" };
  let tokenResponse: { challenge: string; token: string } | undefined;
  vi.stubGlobal("fetch", async (input: string, init?: RequestInit) => {
    switch (String(input)) {
      case `${issuer}/.well-known/openid-configuration`:
        return Response.json({ issuer, authorization_endpoint: `${issuer}/authorize`, token_endpoint: tokenEndpoint,
          jwks_uri: `${issuer}/jwks`, response_types_supported: ["code"], id_token_signing_alg_values_supported: ["RS256"],
        });
      case `${issuer}/jwks`:
        return Response.json({ keys: [jwk] });
      case `${issuer}/token`: {
        const body = new URLSearchParams(String(init?.body));
        const challenge = createHash("sha256").update(body.get("code_verifier") ?? "").digest("base64url");
        if (body.get("code") !== "confirmed" || challenge !== tokenResponse?.challenge) {
          return Response.json({ error: "invalid_grant" }, { status: 400 });
        }
        return Response.json({ access_token: "provider-token", token_type: "Bearer", id_token: tokenResponse.token });
      }
      default:
        throw new Error("Unexpected identity provider request");
    }
  });
  return {
    async callback({ app, owner }: Fixture, attempt: Awaited<ReturnType<typeof startOidc>>, session?: string,
      overrides: { state?: string; nonce?: string; untrustedKey?: boolean } = {},
    ) {
      const params = attempt.url.searchParams;
      tokenResponse = {
        challenge: params.get("code_challenge")!,
        token: await new SignJWT({ nonce: overrides.nonce ?? params.get("nonce"), email: `${owner.username}@example.test` })
          .setProtectedHeader({ alg: "RS256", kid: "id-signing" })
          .setIssuer(issuer).setSubject("provider-subject-987").setAudience("jait-test")
          .setIssuedAt().setExpirationTime("5m").sign(overrides.untrustedKey ? untrusted.privateKey : keys.privateKey),
      };
      return app.inject({ method: "GET", url: "/api/auth/oidc/callback",
        query: { state: overrides.state ?? params.get("state")!, code: "confirmed" },
        cookies: { [attempt.cookie.name]: attempt.cookie.value, ...(session ? { jait_token: session } : {}) },
      });
    },
  };
}
/*__jait_scope_open__*/{
let fixture: Awaited<ReturnType<typeof openFixture>>;
const __jait_hook_2711 = async () => { fixture = await openFixture(); };
const __jait_hook_2773 = async () => { vi.unstubAllGlobals(); await fixture.close(); };
await __jait_hook_2711();
try {
await (async()=>{

    const { app, owner, teammate, login } = fixture;
    const provider = await useIdentityProvider();
    const ownerSession = await login(owner.username);
    const teammateSession = await login(teammate.username);

    const signIn = await startOidc(fixture);
    __jait_capture(5, ((await provider.callback(fixture, signIn)).headers.location));

    const link = await startOidc(fixture, ownerSession);
    __jait_capture(6, ((await provider.callback(fixture, link, teammateSession)).headers.location));
    const validLink = await startOidc(fixture, ownerSession);
    __jait_capture(7, ((await provider.callback(fixture, validLink, ownerSession)).headers.location));
    const takeover = await startOidc(fixture, teammateSession);
    __jait_capture(8, ((await provider.callback(fixture, takeover, teammateSession)).headers.location));

    const accepted = await provider.callback(fixture, await startOidc(fixture));
    __jait_capture(9, (accepted.headers.location));
    const session = accepted.cookies.find(entry => entry.name === "jait_token");
    __jait_capture(10, (session));
    const restored = await app.inject({ method: "POST", url: "/api/auth/refresh", cookies: { jait_token: session!.value } });
    __jait_capture(11, (restored.json().user), ({ id: owner.id, username: owner.username }));

    const removed = await app.inject({ method: "DELETE", url: "/api/auth/oidc/link", headers: postHeaders,
      cookies: { jait_token: ownerSession }, payload: { password },
    });
    __jait_capture(12, (removed.statusCode));
    __jait_capture(13, ((await provider.callback(fixture, await startOidc(fixture))).headers.location));
  
})();

} finally {
await __jait_hook_2773();
}
}

break;
}
case "tailstatic_packages_gateway_src_routes_auth_methods_test_ts_155_3": {

const { default: cookie } = await import((typeof Bun!=="undefined"?Bun.resolveSync("@fastify/cookie", __jait_original_dir):__jait_require.resolve("@fastify/cookie")));
const { default: Fastify } = await import((typeof Bun!=="undefined"?Bun.resolveSync("fastify", __jait_original_dir):__jait_require.resolve("fastify")));
const { exportJWK, generateKeyPair, SignJWT } = await import((typeof Bun!=="undefined"?Bun.resolveSync("jose", __jait_original_dir):__jait_require.resolve("jose")));
const origin = "https://jait.example.test";
const issuer = "https://identity.example.test";
const password = "fixture-account-password";
const postHeaders = { origin };
async function openFixture(provider: { issuer: string; label?: string } = { issuer, label: "Work SSO" }) {
  const { db, sqlite } = await openDatabase(":memory:");
  migrateDatabase(sqlite);
  const users = new UserService(db);
  const owner = users.createUser("workstation-owner", password);
  const teammate = users.createUser("invited-teammate", password);
  const app = Fastify();
  app.register(cookie);
  registerAuthRoutes(app, {
    ...loadConfig(), authOrigin: origin,
    authOidc: { ...provider, clientId: "jait-test", clientSecret: "fixture-only", endpointHosts: [] },
  }, users);
  const login = async (username: string) => {
    const response = await app.inject({ method: "POST", url: "/api/auth/login", payload: { username, password } });
    __jait_capture(0, (response.statusCode));
    __jait_capture(1, (response.cookies[0]));
    return response.cookies[0]!.value;
  };
  return { app, users, owner, teammate, login, close: async () => { await app.close(); sqlite.close(); } };
}
type Fixture = Awaited<ReturnType<typeof openFixture>>;
async function startOidc({ app }: Fixture, session?: string) {
  const res = await app.inject({ method: "POST", headers: postHeaders,
    url: session ? "/api/auth/oidc/link" : "/api/auth/oidc/start",
    cookies: session ? { jait_token: session } : undefined,
    payload: session ? { password } : undefined,
  });
  __jait_capture(2, (res.statusCode));
  const url = new URL(res.json().url);
  __jait_capture(3, (url.searchParams.get("code_challenge_method")));
  __jait_capture(4, (url.searchParams.get("redirect_uri")), (`${origin}/api/auth/oidc/callback`));
  return { url, cookie: res.cookies[0]! };
}
async function useIdentityProvider({ tokenEndpoint = `${issuer}/token` } = {}) {
  const keys = await generateKeyPair("RS256", { extractable: true });
  const untrusted = await generateKeyPair("RS256");
  const jwk = { ...await exportJWK(keys.publicKey), kid: "id-signing", alg: "RS256", use: "sig" };
  let tokenResponse: { challenge: string; token: string } | undefined;
  vi.stubGlobal("fetch", async (input: string, init?: RequestInit) => {
    switch (String(input)) {
      case `${issuer}/.well-known/openid-configuration`:
        return Response.json({ issuer, authorization_endpoint: `${issuer}/authorize`, token_endpoint: tokenEndpoint,
          jwks_uri: `${issuer}/jwks`, response_types_supported: ["code"], id_token_signing_alg_values_supported: ["RS256"],
        });
      case `${issuer}/jwks`:
        return Response.json({ keys: [jwk] });
      case `${issuer}/token`: {
        const body = new URLSearchParams(String(init?.body));
        const challenge = createHash("sha256").update(body.get("code_verifier") ?? "").digest("base64url");
        if (body.get("code") !== "confirmed" || challenge !== tokenResponse?.challenge) {
          return Response.json({ error: "invalid_grant" }, { status: 400 });
        }
        return Response.json({ access_token: "provider-token", token_type: "Bearer", id_token: tokenResponse.token });
      }
      default:
        throw new Error("Unexpected identity provider request");
    }
  });
  return {
    async callback({ app, owner }: Fixture, attempt: Awaited<ReturnType<typeof startOidc>>, session?: string,
      overrides: { state?: string; nonce?: string; untrustedKey?: boolean } = {},
    ) {
      const params = attempt.url.searchParams;
      tokenResponse = {
        challenge: params.get("code_challenge")!,
        token: await new SignJWT({ nonce: overrides.nonce ?? params.get("nonce"), email: `${owner.username}@example.test` })
          .setProtectedHeader({ alg: "RS256", kid: "id-signing" })
          .setIssuer(issuer).setSubject("provider-subject-987").setAudience("jait-test")
          .setIssuedAt().setExpirationTime("5m").sign(overrides.untrustedKey ? untrusted.privateKey : keys.privateKey),
      };
      return app.inject({ method: "GET", url: "/api/auth/oidc/callback",
        query: { state: overrides.state ?? params.get("state")!, code: "confirmed" },
        cookies: { [attempt.cookie.name]: attempt.cookie.value, ...(session ? { jait_token: session } : {}) },
      });
    },
  };
}
/*__jait_scope_open__*/{
let fixture: Awaited<ReturnType<typeof openFixture>>;
const __jait_hook_2711 = async () => { fixture = await openFixture(); };
const __jait_hook_2773 = async () => { vi.unstubAllGlobals(); await fixture.close(); };
await __jait_hook_2711();
try {
await (async()=>{

    const { owner, login } = fixture;
    const provider = await useIdentityProvider();
    const session = await login(owner.username);
    for (const invalid of [{ state: "unexpected" }, { nonce: "unexpected" }, { untrustedKey: true }]) {
      const attempt = await startOidc(fixture, session);
      __jait_capture(5, ((await provider.callback(fixture, attempt, session, invalid)).headers.location));
      __jait_capture(6, ((await provider.callback(fixture, attempt, session)).headers.location));
    }
  
})();

} finally {
await __jait_hook_2773();
}
}

break;
}
case "tailstatic_packages_gateway_src_routes_auth_methods_test_ts_166_3": {

const { default: cookie } = await import((typeof Bun!=="undefined"?Bun.resolveSync("@fastify/cookie", __jait_original_dir):__jait_require.resolve("@fastify/cookie")));
const { default: Fastify } = await import((typeof Bun!=="undefined"?Bun.resolveSync("fastify", __jait_original_dir):__jait_require.resolve("fastify")));
const { exportJWK, generateKeyPair, SignJWT } = await import((typeof Bun!=="undefined"?Bun.resolveSync("jose", __jait_original_dir):__jait_require.resolve("jose")));
const origin = "https://jait.example.test";
const issuer = "https://identity.example.test";
const password = "fixture-account-password";
const postHeaders = { origin };
async function openFixture(provider: { issuer: string; label?: string } = { issuer, label: "Work SSO" }) {
  const { db, sqlite } = await openDatabase(":memory:");
  migrateDatabase(sqlite);
  const users = new UserService(db);
  const owner = users.createUser("workstation-owner", password);
  const teammate = users.createUser("invited-teammate", password);
  const app = Fastify();
  app.register(cookie);
  registerAuthRoutes(app, {
    ...loadConfig(), authOrigin: origin,
    authOidc: { ...provider, clientId: "jait-test", clientSecret: "fixture-only", endpointHosts: [] },
  }, users);
  const login = async (username: string) => {
    const response = await app.inject({ method: "POST", url: "/api/auth/login", payload: { username, password } });
    __jait_capture(0, (response.statusCode));
    __jait_capture(1, (response.cookies[0]));
    return response.cookies[0]!.value;
  };
  return { app, users, owner, teammate, login, close: async () => { await app.close(); sqlite.close(); } };
}
type Fixture = Awaited<ReturnType<typeof openFixture>>;
async function startOidc({ app }: Fixture, session?: string) {
  const res = await app.inject({ method: "POST", headers: postHeaders,
    url: session ? "/api/auth/oidc/link" : "/api/auth/oidc/start",
    cookies: session ? { jait_token: session } : undefined,
    payload: session ? { password } : undefined,
  });
  __jait_capture(2, (res.statusCode));
  const url = new URL(res.json().url);
  __jait_capture(3, (url.searchParams.get("code_challenge_method")));
  __jait_capture(4, (url.searchParams.get("redirect_uri")), (`${origin}/api/auth/oidc/callback`));
  return { url, cookie: res.cookies[0]! };
}
async function useIdentityProvider({ tokenEndpoint = `${issuer}/token` } = {}) {
  const keys = await generateKeyPair("RS256", { extractable: true });
  const untrusted = await generateKeyPair("RS256");
  const jwk = { ...await exportJWK(keys.publicKey), kid: "id-signing", alg: "RS256", use: "sig" };
  let tokenResponse: { challenge: string; token: string } | undefined;
  vi.stubGlobal("fetch", async (input: string, init?: RequestInit) => {
    switch (String(input)) {
      case `${issuer}/.well-known/openid-configuration`:
        return Response.json({ issuer, authorization_endpoint: `${issuer}/authorize`, token_endpoint: tokenEndpoint,
          jwks_uri: `${issuer}/jwks`, response_types_supported: ["code"], id_token_signing_alg_values_supported: ["RS256"],
        });
      case `${issuer}/jwks`:
        return Response.json({ keys: [jwk] });
      case `${issuer}/token`: {
        const body = new URLSearchParams(String(init?.body));
        const challenge = createHash("sha256").update(body.get("code_verifier") ?? "").digest("base64url");
        if (body.get("code") !== "confirmed" || challenge !== tokenResponse?.challenge) {
          return Response.json({ error: "invalid_grant" }, { status: 400 });
        }
        return Response.json({ access_token: "provider-token", token_type: "Bearer", id_token: tokenResponse.token });
      }
      default:
        throw new Error("Unexpected identity provider request");
    }
  });
  return {
    async callback({ app, owner }: Fixture, attempt: Awaited<ReturnType<typeof startOidc>>, session?: string,
      overrides: { state?: string; nonce?: string; untrustedKey?: boolean } = {},
    ) {
      const params = attempt.url.searchParams;
      tokenResponse = {
        challenge: params.get("code_challenge")!,
        token: await new SignJWT({ nonce: overrides.nonce ?? params.get("nonce"), email: `${owner.username}@example.test` })
          .setProtectedHeader({ alg: "RS256", kid: "id-signing" })
          .setIssuer(issuer).setSubject("provider-subject-987").setAudience("jait-test")
          .setIssuedAt().setExpirationTime("5m").sign(overrides.untrustedKey ? untrusted.privateKey : keys.privateKey),
      };
      return app.inject({ method: "GET", url: "/api/auth/oidc/callback",
        query: { state: overrides.state ?? params.get("state")!, code: "confirmed" },
        cookies: { [attempt.cookie.name]: attempt.cookie.value, ...(session ? { jait_token: session } : {}) },
      });
    },
  };
}
/*__jait_scope_open__*/{
let fixture: Awaited<ReturnType<typeof openFixture>>;
const __jait_hook_2711 = async () => { fixture = await openFixture(); };
const __jait_hook_2773 = async () => { vi.unstubAllGlobals(); await fixture.close(); };
await __jait_hook_2711();
try {
await (async()=>{

    await useIdentityProvider({ tokenEndpoint: "https://unexpected.example.test/token" });
    const result = await fixture.app.inject({ method: "POST", url: "/api/auth/oidc/start", headers: postHeaders });
    __jait_capture(5, (result.statusCode));
    __jait_capture(6, (result.cookies));
  
})();

} finally {
await __jait_hook_2773();
}
}

break;
}
default: throw new Error('unknown tailstatic fixture');
 }
 return __jait_observations;
}
