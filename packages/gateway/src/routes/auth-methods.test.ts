import cookie from "@fastify/cookie";
import Fastify from "fastify";
import { createHash } from "node:crypto";
import { exportJWK, generateKeyPair, SignJWT } from "jose";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import { loadConfig } from "../config.js";
import { migrateDatabase, openDatabase } from "../db/index.js";
import { UserService } from "../services/users.js";
import { registerAuthRoutes } from "./auth.js";

const origin = "https://jait.example.test";
const issuer = "https://identity.example.test";
const password = "fixture-account-password";
const postHeaders = { origin };

type FixtureProvider = Pick<NonNullable<ReturnType<typeof loadConfig>["authOidc"]>,
  "issuer" | "label" | "allowedGroup" | "autoProvision">;

async function openFixture(provider: FixtureProvider = { issuer, label: "Work SSO" }) {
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
    expect(response.statusCode).toBe(200);
    expect(response.cookies[0]).toMatchObject({ name: "jait_token", httpOnly: true, secure: true });
    return response.cookies[0]!.value;
  };
  return { app, users, owner, teammate, login, close: async () => { await app.close(); sqlite.close(); } };
}

it.each([
  { issuer: "https://accounts.google.com", expected: { label: "Google", icon: "google" } },
  { issuer: "https://login.microsoftonline.com/tenant/v2.0", label: "Work account", expected: { label: "Work account", icon: "microsoft" } },
  { issuer, label: "GitHub", expected: { label: "GitHub", icon: "github" } },
  { issuer: "https://example.okta.com/oauth2/default", expected: { label: "Okta", icon: "okta" } },
  { issuer: "https://accounts.google.com.example.test", expected: { label: "Single sign-on", icon: null } },
])("advertises the provider's login appearance for $issuer", async ({ issuer, label, expected }) => {
  const fixture = await openFixture({ issuer, label });
  try {
    const response = await fixture.app.inject("/api/auth/methods");
    expect(response.statusCode).toBe(200);
    expect(response.json()).toEqual({ passkeys: true, oidc: expected });
  } finally {
    await fixture.close();
  }
});

describe("gateway sign-in methods", () => {
  let fixture: Awaited<ReturnType<typeof openFixture>>;
  beforeEach(async () => { fixture = await openFixture(); });
  afterEach(async () => { vi.unstubAllGlobals(); await fixture.close(); });

  it("requires the configured origin and current password to start passkey enrollment", async () => {
    const { app, owner, login } = fixture;
    const url = "/api/auth/passkeys/register/options";
    const session = await login(owner.username);
    const headers = { origin, cookie: `jait_token=${session}` };
    expect((await app.inject({ method: "POST", url, headers: postHeaders, payload: { password } })).statusCode).toBe(401);
    expect((await app.inject({ method: "POST", url, headers: { ...headers, origin: issuer }, payload: { password } })).statusCode).toBe(403);
    expect((await app.inject({ method: "POST", url, headers, payload: { password: "wrong password" } })).statusCode).toBe(403);
    const result = await app.inject({ method: "POST", url, headers, payload: { password } });
    expect(result.statusCode).toBe(200);
    expect(result.json()).toMatchObject({
      rp: { id: "jait.example.test" }, user: { id: Buffer.from(owner.id).toString("base64url") },
      authenticatorSelection: { residentKey: "required", userVerification: "required" },
    });
    expect(result.cookies[0]).toMatchObject({ httpOnly: true, secure: true, sameSite: "Lax" });
  });

  it("requires the configured origin and current password to remove an owned passkey", async () => {
    const { app, users, owner, teammate, login } = fixture;
    for (const [id, userId] of [["owner-key", owner.id], ["other-key", teammate.id]] as const) {
      expect(users.addPasskey({
        id, userId, publicKey: "fixture-key", counter: 7, label: "Security key",
        createdAt: "2026-01-02T03:04:05.000Z",
      })).toBe(true);
    }
    const session = await login(owner.username);
    const remove = (id: string, headers: Record<string, string>, suppliedPassword = password) =>
      app.inject({ method: "DELETE", url: `/api/auth/passkeys/${id}`, headers, payload: { password: suppliedPassword } });
    const sessionHeaders = { origin, cookie: `jait_token=${session}` };
    const unauthenticated = await remove("owner-key", { origin });
    expect(unauthenticated.statusCode).toBe(401);
    expect(unauthenticated.json()).toEqual({ detail: "login_required" });
    for (const headers of [{ cookie: sessionHeaders.cookie }, { ...sessionHeaders, origin: issuer }]) {
      const denied = await remove("owner-key", headers);
      expect(denied.statusCode).toBe(403);
      expect(denied.headers["cache-control"]).toBe("no-store");
      expect(denied.json()).toEqual({ detail: "Invalid sign-in origin" });
    }
    const wrongPassword = await remove("owner-key", sessionHeaders, "wrong password");
    expect(wrongPassword.statusCode).toBe(403);
    expect(wrongPassword.json()).toEqual({ detail: "Incorrect password" });
    for (const [id, status] of [["other-key", 404], ["owner-key", 204], ["owner-key", 404]] as const) {
      const result = await remove(id, sessionHeaders);
      expect(result.statusCode).toBe(status);
      expect(result.headers["cache-control"]).toBe("no-store");
      if (status === 204) expect(result.body).toBe("");
      else expect(result.json()).toEqual({ detail: "Passkey not found" });
    }
    expect(users.listPasskeys(owner.id)).toEqual([]);
    expect(users.listPasskeys(teammate.id).map(({ id }) => id)).toEqual(["other-key"]);
  });

  it("consumes an enrollment challenge when verification fails", async () => {
    const { app, owner, login } = fixture;
    const session = await login(owner.username);
    const options = await app.inject({ method: "POST", url: "/api/auth/passkeys/register/options",
      headers: { origin }, cookies: { jait_token: session }, payload: { password },
    });
    const challenge = options.cookies[0]!;
    const verify = () => app.inject({ method: "POST", url: "/api/auth/passkeys/register/verify",
      headers: { origin }, cookies: { jait_token: session, [challenge.name]: challenge.value }, payload: {},
    });
    expect((await verify()).json()).toEqual({ detail: "Passkey enrollment failed" });
    expect((await verify()).json()).toEqual({ detail: "Start passkey enrollment again" });
  });

  it("links a verified OIDC subject, signs into the same Jait account, and revokes the link", async () => {
    const { app, owner, teammate, login } = fixture;
    const provider = await useIdentityProvider();
    const ownerSession = await login(owner.username);
    const teammateSession = await login(teammate.username);

    const signIn = await startOidc(fixture);
    expect((await provider.callback(fixture, signIn)).headers.location).toBe("/?sign-in=unlinked");

    const link = await startOidc(fixture, ownerSession);
    expect((await provider.callback(fixture, link, teammateSession)).headers.location).toBe("/settings?tab=general&sign-in=failed");
    const validLink = await startOidc(fixture, ownerSession);
    expect((await provider.callback(fixture, validLink, ownerSession)).headers.location).toBe("/settings?tab=general&sign-in=linked");
    const takeover = await startOidc(fixture, teammateSession);
    expect((await provider.callback(fixture, takeover, teammateSession)).headers.location).toBe("/settings?tab=general&sign-in=failed");

    const accepted = await provider.callback(fixture, await startOidc(fixture));
    expect(accepted.headers.location).toBe("/");
    const session = accepted.cookies.find(entry => entry.name === "jait_token");
    expect(session).toMatchObject({ httpOnly: true, secure: true });
    const restored = await app.inject({ method: "POST", url: "/api/auth/refresh", cookies: { jait_token: session!.value } });
    expect(restored.json().user).toEqual({ id: owner.id, username: owner.username });

    const removed = await app.inject({ method: "DELETE", url: "/api/auth/oidc/link", headers: postHeaders,
      cookies: { jait_token: ownerSession }, payload: { password },
    });
    expect(removed.statusCode).toBe(204);
    expect((await provider.callback(fixture, await startOidc(fixture))).headers.location).toBe("/?sign-in=unlinked");
  });

  it("provisions only signed-in group members and never adopts an existing account by name", async () => {
    await fixture.close();
    fixture = await openFixture({ issuer, allowedGroup: "jait-members", autoProvision: true });
    const { app, owner, users } = fixture;
    const provider = await useIdentityProvider({ basicOnly: true });
    const initialCount = users.countUsers();

    for (const groups of [undefined, "jait-members", ["another-group"]]) {
      const denied = await provider.callback(fixture, await startOidc(fixture), undefined, { groups });
      expect(denied.headers.location).toBe("/?sign-in=failed");
    }
    expect(users.countUsers()).toBe(initialCount);

    const attempt = await startOidc(fixture);
    expect(attempt.url.searchParams.get("scope")).toBe("openid profile");
    const membership = { groups: ["jait-members"], preferredUsername: owner.username };
    const accepted = await provider.callback(fixture, attempt, undefined, membership);
    expect(provider.requests.at(-1)).toEqual({ hadBasic: true, hadSecretInBody: false });
    expect(accepted.headers.location).toBe("/");
    const member = users.findOidcUser(issuer, "provider-subject-987")!;
    expect(member.username).toMatch(/^workstation-owner-[a-f0-9]{12}$/);
    expect(users.isOwner(member.id)).toBe(false);
    expect(users.isOwner(owner.id)).toBe(true);
    expect(users.verifyCredentials(member.username, password)).toBeNull();

    const again = await provider.callback(fixture, await startOidc(fixture), undefined, membership);
    expect(again.headers.location).toBe("/");
    const token = again.cookies.find(entry => entry.name === "jait_token")!;
    const session = await app.inject({ url: "/api/auth/me", cookies: { jait_token: token.value } });
    expect(session.json().id).toBe(member.id);
    expect(users.countUsers()).toBe(initialCount + 1);
    const removed = await provider.callback(fixture, await startOidc(fixture));
    expect(removed.headers.location).toBe("/?sign-in=failed");
  });

  it("rejects unexpected OIDC state, nonce, signing key and replayed callbacks", async () => {
    const { owner, login } = fixture;
    const provider = await useIdentityProvider();
    const session = await login(owner.username);
    for (const invalid of [{ state: "unexpected" }, { nonce: "unexpected" }, { untrustedKey: true }]) {
      const attempt = await startOidc(fixture, session);
      expect((await provider.callback(fixture, attempt, session, invalid)).headers.location).toBe("/settings?tab=general&sign-in=failed");
      expect((await provider.callback(fixture, attempt, session)).headers.location).toBe("/?sign-in=failed");
    }
  });

  it("rejects provider metadata that points outside the configured endpoint hosts", async () => {
    await useIdentityProvider({ tokenEndpoint: "https://unexpected.example.test/token" });
    const result = await fixture.app.inject({ method: "POST", url: "/api/auth/oidc/start", headers: postHeaders });
    expect(result.statusCode).toBe(502);
    expect(result.cookies).toEqual([]);
  });
});

type Fixture = Awaited<ReturnType<typeof openFixture>>;
async function startOidc({ app }: Fixture, session?: string) {
  const res = await app.inject({ method: "POST", headers: postHeaders,
    url: session ? "/api/auth/oidc/link" : "/api/auth/oidc/start",
    cookies: session ? { jait_token: session } : undefined,
    payload: session ? { password } : undefined,
  });
  expect(res.statusCode, res.body).toBe(200);
  const url = new URL(res.json().url);
  expect(url.searchParams.get("code_challenge_method")).toBe("S256");
  expect(url.searchParams.get("redirect_uri")).toBe(`${origin}/api/auth/oidc/callback`);
  return { url, cookie: res.cookies[0]! };
}

async function useIdentityProvider({ tokenEndpoint = `${issuer}/token`, basicOnly = false } = {}) {
  const keys = await generateKeyPair("RS256", { extractable: true });
  const untrusted = await generateKeyPair("RS256");
  const jwk = { ...await exportJWK(keys.publicKey), kid: "id-signing", alg: "RS256", use: "sig" };
  let tokenResponse: { challenge: string; token: string } | undefined;
  const requests: { hadBasic: boolean; hadSecretInBody: boolean }[] = [];
  vi.stubGlobal("fetch", async (input: string, init?: RequestInit) => {
    switch (String(input)) {
      case `${issuer}/.well-known/openid-configuration`:
        return Response.json({ issuer, authorization_endpoint: `${issuer}/authorize`, token_endpoint: tokenEndpoint,
          jwks_uri: `${issuer}/jwks`, response_types_supported: ["code"], id_token_signing_alg_values_supported: ["RS256"],
          ...(basicOnly ? { token_endpoint_auth_methods_supported: ["client_secret_basic"] } : {}),
        });
      case `${issuer}/jwks`:
        return Response.json({ keys: [jwk] });
      case `${issuer}/token`: {
        const body = new URLSearchParams(String(init?.body));
        requests.push({
          hadBasic: new Headers(init?.headers).get("authorization") === `Basic ${Buffer.from("jait%2Dtest:fixture%2Donly").toString("base64")}`,
          hadSecretInBody: body.has("client_secret"),
        });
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
    requests,
    async callback({ app, owner }: Fixture, attempt: Awaited<ReturnType<typeof startOidc>>, session?: string,
      overrides: { state?: string; nonce?: string; untrustedKey?: boolean; groups?: unknown; preferredUsername?: string } = {},
    ) {
      const params = attempt.url.searchParams;
      tokenResponse = {
        challenge: params.get("code_challenge")!,
        token: await new SignJWT({ nonce: overrides.nonce ?? params.get("nonce"), email: `${owner.username}@example.test`,
          groups: overrides.groups, preferred_username: overrides.preferredUsername })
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
