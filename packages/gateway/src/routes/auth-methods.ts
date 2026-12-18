import { randomBytes } from "node:crypto";
import type { FastifyInstance, FastifyReply, FastifyRequest } from "fastify";
import * as webauthn from "@simplewebauthn/server";
import * as oidc from "openid-client";
import type { AppConfig } from "../config.js";
import { requireAuth, resolveAuth, type AuthUser } from "../security/http-auth.js";
import { SSRFGuard } from "../security/ssrf-guard.js";
import type { UserService } from "../services/users.js";

const LIFETIME_SECONDS = 300;
const OIDC_CALLBACK = "/api/auth/oidc/callback";
type Attempt =
  | { kind: "registration"; challenge: string; userId: string; label: string }
  | { kind: "passkey"; challenge: string }
  | { kind: "oidc"; state: string; nonce: string; verifier: string; userId?: string };

export function authOrigin(config: AppConfig): URL | undefined {
  if (!config.authOrigin) return;
  const url = new URL(config.authOrigin);
  if (url.origin !== config.authOrigin.replace(/\/$/, "") ||
      (url.protocol !== "https:" && !(url.protocol === "http:" && url.hostname === "localhost"))) {
    throw new Error("JAIT_AUTH_ORIGIN must be an HTTPS origin or http://localhost for development");
  }
  return url;
}

const oidcBrands = [
  { icon: "google", label: "Google", hosts: ["accounts.google.com"], aliases: [] },
  { icon: "microsoft", label: "Microsoft", hosts: ["login.microsoftonline.com", "login.microsoftonline.us", "login.live.com", ".b2clogin.com"], aliases: ["microsoft entra id", "entra id", "azure ad"] },
  { icon: "github", label: "GitHub", hosts: ["github.com"], aliases: [] },
  { icon: "gitlab", label: "GitLab", hosts: ["gitlab.com"], aliases: [] },
  { icon: "apple", label: "Apple", hosts: ["appleid.apple.com"], aliases: [] },
  { icon: "okta", label: "Okta", hosts: [".okta.com", ".okta-emea.com", ".oktapreview.com"], aliases: [] },
  { icon: "auth0", label: "Auth0", hosts: [".auth0.com"], aliases: [] },
];

function oidcAppearance(settings: NonNullable<AppConfig["authOidc"]>) {
  const { hostname } = new URL(settings.issuer);
  const label = settings.label?.toLowerCase();
  const brand = oidcBrands.find(({ hosts }) => hosts.some(host =>
    host.startsWith(".") ? hostname.endsWith(host) : hostname === host,
  )) ?? oidcBrands.find(brand => label === brand.label.toLowerCase() || (label && brand.aliases.includes(label)));
  return { label: settings.label ?? brand?.label ?? "Single sign-on", icon: brand?.icon ?? null };
}

function oidcProvider(settings: NonNullable<AppConfig["authOidc"]>) {
  const issuer = new URL(settings.issuer);
  const guard = new SSRFGuard({ allowedHosts: [issuer.hostname, ...settings.endpointHosts] });
  function validate(url: URL) {
    guard.validate(url.href);
    if (url.protocol !== "https:" || url.username || url.password || url.hash) throw new Error("Invalid OIDC endpoint");
  }
  validate(issuer);
  if (issuer.search) throw new Error("Invalid OIDC issuer");
  const basic = oidc.ClientSecretBasic(settings.clientSecret);
  const post = oidc.ClientSecretPost(settings.clientSecret);
  const authenticate: oidc.ClientAuth = (metadata, client, body, headers) => {
    const methods = metadata.token_endpoint_auth_methods_supported;
    if (!methods || methods.includes("client_secret_post")) post(metadata, client, body, headers);
    else if (methods.includes("client_secret_basic")) basic(metadata, client, body, headers);
    else throw new Error("OIDC provider does not support client secret authentication");
  };
  let discovery: Promise<oidc.Configuration> | undefined;
  return () => {
    discovery ??= oidc.discovery(issuer, settings.clientId, settings.clientSecret, authenticate, {
      [oidc.customFetch]: (url, options) => {
        validate(new URL(url));
        return fetch(url, { ...options, redirect: "error" });
      },
      execute: [oidc.enableNonRepudiationChecks],
      timeout: 10,
    }).then(configuration => {
      const metadata = configuration.serverMetadata();
      for (const endpoint of [metadata.authorization_endpoint, metadata.token_endpoint, metadata.jwks_uri]) {
        if (!endpoint) throw new Error("OIDC provider is missing a required endpoint");
        validate(new URL(endpoint));
      }
      return configuration;
    }).catch((error: unknown) => {
      discovery = undefined;
      throw error;
    });
    return discovery;
  };
}

export function registerAuthMethodRoutes(
  app: FastifyInstance, config: AppConfig, users: UserService,
  issueSession: (reply: FastifyReply, user: AuthUser) => Promise<{ access_token: string; user: AuthUser }>,
) {
  const origin = authOrigin(config);
  const provider = origin && config.authOidc;
  const getProvider = provider && oidcProvider(provider);
  const appearance = provider ? oidcAppearance(provider) : null;
  app.get("/api/auth/methods", async (_request, reply) => {
    reply.header("Cache-Control", "no-store");
    return { passkeys: Boolean(origin), oidc: appearance };
  });
  if (!origin) return;

  const rpID = origin.hostname;
  const secure = origin.protocol === "https:";
  const pending = new Map<string, { expires: number; attempt: Attempt }>();
  const cookieName = (kind: Attempt["kind"]) => `${secure ? "__Host-" : ""}jait_auth_${kind}`;
  const cookieOptions = { httpOnly: true, secure, sameSite: "lax" as const, path: "/" };
  const options = { bodyLimit: 64 * 1024, onRequest: async (request: FastifyRequest, reply: FastifyReply) => {
    reply.header("Cache-Control", "no-store");
    if (request.headers.origin !== origin.origin) return reply.code(403).send({ detail: "Invalid sign-in origin" });
  } };

  function begin(request: FastifyRequest, reply: FastifyReply, attempt: Attempt): boolean {
    const now = Date.now();
    const name = cookieName(attempt.kind);
    const previous = request.cookies[name];
    if (previous) pending.delete(previous);
    for (const [id, entry] of pending) {
      if (entry.expires <= now) pending.delete(id);
    }
    if (pending.size >= 2048) return false;
    const id = randomBytes(32).toString("base64url");
    pending.set(id, { expires: now + LIFETIME_SECONDS * 1000, attempt });
    reply.setCookie(name, id, { ...cookieOptions, maxAge: LIFETIME_SECONDS });
    return true;
  }

  function consume<K extends Attempt["kind"]>(request: FastifyRequest, reply: FastifyReply, kind: K) {
    const name = cookieName(kind);
    const id = request.cookies[name];
    if (!id) return;
    const entry = pending.get(id);
    if (!entry || entry.attempt.kind !== kind) return;
    pending.delete(id);
    reply.clearCookie(name, cookieOptions);
    if (entry.expires > Date.now()) return entry.attempt as Extract<Attempt, { kind: K }>;
  }

  function reauthenticated(request: FastifyRequest, user: AuthUser): boolean {
    const { password } = (request.body ?? {}) as { password?: unknown };
    return typeof password === "string" && users.verifyCredentials(user.username, password)?.id === user.id;
  }

  app.get("/api/auth/account-methods", async (request, reply) => {
    reply.header("Cache-Control", "no-store");
    const user = await requireAuth(request, reply, config.jwtSecret);
    if (!user) return;
    return {
      passkeys: users.listPasskeys(user.id).map(({ id, label, createdAt }) => ({ id, label, createdAt })),
      oidcLinked: Boolean(provider && users.hasOidcLink(user.id, provider.issuer)),
    };
  });

  app.post("/api/auth/passkeys/register/options", options, async (request, reply) => {
    const user = await requireAuth(request, reply, config.jwtSecret);
    if (!user) return;
    if (!reauthenticated(request, user)) return reply.code(403).send({ detail: "Incorrect password" });
    const { label } = request.body as { label?: unknown };
    const credentials = users.listPasskeys(user.id);
    if (credentials.length >= 20) return reply.code(409).send({ detail: "Passkey limit reached" });
    const data = await webauthn.generateRegistrationOptions({
      rpName: "Jait", rpID, userName: user.username, userID: new TextEncoder().encode(user.id),
      excludeCredentials: credentials.map(({ id }) => ({ id })), attestationType: "none",
      authenticatorSelection: { residentKey: "required", userVerification: "required" },
    });
    if (!begin(request, reply, { kind: "registration", challenge: data.challenge, userId: user.id,
      label: typeof label === "string" ? label.trim().slice(0, 80) || "Passkey" : "Passkey",
    })) return reply.code(429).send({ detail: "Too many sign-in requests" });
    return data;
  });

  app.post("/api/auth/passkeys/register/verify", options, async (request, reply) => {
    const user = await requireAuth(request, reply, config.jwtSecret);
    if (!user) return;
    const attempt = consume(request, reply, "registration");
    if (!attempt || attempt.userId !== user.id) return reply.code(400).send({ detail: "Start passkey enrollment again" });
    let result;
    try {
      result = await webauthn.verifyRegistrationResponse({
        response: request.body as webauthn.RegistrationResponseJSON, expectedChallenge: attempt.challenge,
        expectedOrigin: origin.origin, expectedRPID: rpID, requireUserVerification: true,
      });
    } catch {
      return reply.code(400).send({ detail: "Passkey enrollment failed" });
    }
    if (!result.verified || !result.registrationInfo) return reply.code(400).send({ detail: "Passkey enrollment failed" });
    const { credential } = result.registrationInfo;
    if (users.listPasskeys(user.id).length >= 20 || !users.addPasskey({
      id: credential.id, userId: user.id, publicKey: Buffer.from(credential.publicKey).toString("base64url"),
      counter: credential.counter, label: attempt.label, createdAt: new Date().toISOString(),
    })) return reply.code(409).send({ detail: "Passkey already registered or limit reached" });
    return reply.code(201).send({ id: credential.id });
  });

  app.delete<{ Params: { id: string } }>("/api/auth/passkeys/:id", options, async (request, reply) => {
    const user = await requireAuth(request, reply, config.jwtSecret);
    if (!user) return;
    if (!reauthenticated(request, user)) return reply.code(403).send({ detail: "Incorrect password" });
    if (!users.removePasskey(user.id, request.params.id)) return reply.code(404).send({ detail: "Passkey not found" });
    return reply.code(204).send();
  });

  app.post("/api/auth/passkeys/login/options", options, async (request, reply) => {
    const data = await webauthn.generateAuthenticationOptions({ rpID, userVerification: "required" });
    if (!begin(request, reply, { kind: "passkey", challenge: data.challenge })) return reply.code(429).send({ detail: "Too many sign-in requests" });
    return data;
  });

  app.post("/api/auth/passkeys/login/verify", options, async (request, reply) => {
    const failed = () => reply.code(401).send({ detail: "Passkey sign-in failed" });
    const attempt = consume(request, reply, "passkey");
    const response = request.body as webauthn.AuthenticationResponseJSON | null;
    if (!attempt || typeof response?.id !== "string") return failed();
    const saved = users.findPasskey(response.id);
    const user = saved && users.findById(saved.userId);
    if (!saved || !user || response.response?.userHandle !== Buffer.from(user.id).toString("base64url")) return failed();
    let result;
    try {
      result = await webauthn.verifyAuthenticationResponse({
        response, expectedChallenge: attempt.challenge, expectedOrigin: origin.origin, expectedRPID: rpID,
        requireUserVerification: true,
        credential: { id: saved.id, publicKey: new Uint8Array(Buffer.from(saved.publicKey, "base64url")), counter: saved.counter },
      });
    } catch {
      return failed();
    }
    if (!result.verified || !users.updatePasskeyCounter(saved.id, saved.counter, result.authenticationInfo.newCounter)) return failed();
    return issueSession(reply, user);
  });

  if (!provider || !getProvider) return;
  const redirectUri = new URL(OIDC_CALLBACK, origin).href;

  const startOidc = async (request: FastifyRequest, reply: FastifyReply, userId?: string) => {
    try {
      const configuration = await getProvider();
      const verifier = oidc.randomPKCECodeVerifier();
      const state = oidc.randomState();
      const nonce = oidc.randomNonce();
      const url = oidc.buildAuthorizationUrl(configuration, {
        redirect_uri: redirectUri, scope: provider.autoProvision ? "openid profile" : "openid", state, nonce,
        code_challenge: await oidc.calculatePKCECodeChallenge(verifier), code_challenge_method: "S256",
      });
      if (!begin(request, reply, { kind: "oidc", verifier, state, nonce, userId })) return reply.code(429).send({ detail: "Too many sign-in requests" });
      return { url: url.href };
    } catch {
      return reply.code(502).send({ detail: "The sign-in provider is unavailable" });
    }
  };

  app.post("/api/auth/oidc/start", options, (request, reply) => startOidc(request, reply));
  app.post("/api/auth/oidc/link", options, async (request, reply) => {
    const user = await requireAuth(request, reply, config.jwtSecret);
    if (!user) return;
    if (!reauthenticated(request, user)) return reply.code(403).send({ detail: "Incorrect password" });
    return startOidc(request, reply, user.id);
  });

  app.delete("/api/auth/oidc/link", options, async (request, reply) => {
    const user = await requireAuth(request, reply, config.jwtSecret);
    if (!user) return;
    if (!reauthenticated(request, user)) return reply.code(403).send({ detail: "Incorrect password" });
    consume(request, reply, "oidc");
    users.unlinkOidcUser(user.id, provider.issuer);
    return reply.code(204).send();
  });

  app.get(OIDC_CALLBACK, { logLevel: "silent" }, async (request, reply) => {
    reply.header("Cache-Control", "no-store").header("Referrer-Policy", "no-referrer");
    const attempt = consume(request, reply, "oidc");
    const destination = attempt?.userId ? "/settings?tab=general&" : "/?";
    const finish = (status: string) => reply.redirect(`${destination}sign-in=${status}`, 303);
    if (!attempt) return finish("failed");
    try {
      if (attempt.userId && (await resolveAuth(request, config.jwtSecret))?.id !== attempt.userId) return finish("failed");
      const callback = new URL(redirectUri);
      callback.search = request.url.slice(OIDC_CALLBACK.length);
      const configuration = await getProvider();
      const tokens = await oidc.authorizationCodeGrant(configuration, callback, {
        pkceCodeVerifier: attempt.verifier, expectedState: attempt.state, expectedNonce: attempt.nonce, idTokenExpected: true,
      });
      const claims = tokens.claims();
      if (!claims || claims.iss !== provider.issuer || !claims.sub) return finish("failed");
      if (provider.allowedGroup && (!Array.isArray(claims.groups) || !claims.groups.includes(provider.allowedGroup))) {
        return finish("failed");
      }
      if (attempt.userId) {
        const existing = users.findOidcUser(claims.iss, claims.sub);
        if (existing?.id === attempt.userId || users.linkOidcUser(attempt.userId, claims.iss, claims.sub)) return finish("linked");
        return finish("failed");
      }
      const user = provider.autoProvision && provider.allowedGroup
        ? users.provisionOidcUser(claims.iss, claims.sub, claims.preferred_username)
        : users.findOidcUser(claims.iss, claims.sub);
      if (!user) return finish("unlinked");
      await issueSession(reply, user);
      return reply.redirect("/", 303);
    } catch {
      return finish("failed");
    }
  });
}
