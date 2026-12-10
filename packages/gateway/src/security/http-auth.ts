import type { FastifyReply, FastifyRequest } from "fastify";
import * as jose from "jose";

export interface AuthUser {
  id: string;
  username: string;
}

function getJwtSecret(secret: string): Uint8Array {
  if (!secret.trim()) throw new Error("JWT secret is not configured");
  return new TextEncoder().encode(secret);
}

export const AUTH_COOKIE_NAME = "jait_token";

/**
 * API paths that an unauthenticated caller must be able to reach: login and
 * registration, plus the endpoints an external provider calls on its own
 * behalf (OAuth and GitHub App manifest callbacks, provider webhooks).
 *
 * Session auth is deliberately skipped for these, so each one must authorise
 * itself: OAuth/manifest callbacks validate a signed `state` token and
 * webhooks validate a provider signature.
 */
const PUBLIC_API_PATHS = new Set([
  "/api/auth/login",
  "/api/auth/methods",
  "/api/auth/passkeys/login/options",
  "/api/auth/passkeys/login/verify",
  "/api/auth/oidc/start",
  "/api/auth/oidc/callback",
  "/api/auth/register",
  "/api/auth/refresh",
  "/api/mobile/discovery",
  "/api/email/oauth/callback",
  "/api/calendar/oauth/callback",
  // GitHub redirects the browser here during App manifest setup, and posts
  // every App webhook here. Neither request carries a Jait session.
  "/api/github/apps/callback",
  "/api/github/apps/webhook",
]);

/** True when `path` may be served without a Jait session. */
export function isPublicApiPath(path: string): boolean {
  return PUBLIC_API_PATHS.has(path);
}

export function extractBearerToken(headerValue: unknown): string | null {
  if (typeof headerValue !== "string") return null;
  const trimmed = headerValue.trim();
  if (!trimmed.toLowerCase().startsWith("bearer ")) return null;
  const token = trimmed.slice(7).trim();
  return token || null;
}

export async function signAuthToken(
  user: AuthUser,
  jwtSecret: string,
): Promise<string> {
  return new jose.SignJWT({ username: user.username })
    .setProtectedHeader({ alg: "HS256", typ: "JWT" })
    .setSubject(user.id)
    .setIssuedAt()
    .setExpirationTime("7d")
    .sign(getJwtSecret(jwtSecret));
}

export async function verifyAuthToken(
  token: string,
  jwtSecret: string,
): Promise<AuthUser | null> {
  try {
    const { payload } = await jose.jwtVerify(token, getJwtSecret(jwtSecret), { algorithms: ["HS256"] });
    const id = typeof payload.sub === "string" ? payload.sub : "";
    const username = typeof payload.username === "string" ? payload.username : "";
    if (!id || !username || payload.purpose) return null;
    return { id, username };
  } catch {
    return null;
  }
}

/**
 * Resolve the authenticated user from a request without sending any response.
 * Unlike `requireAuth`, this never writes a reply — callers decide how to
 * handle the "no session" case. Used by `/api/auth/refresh`, where a missing
 * session is the normal, expected state on a fresh login page (returning 401
 * there would surface a noisy console error in the browser).
 */
export async function resolveAuth(
  request: FastifyRequest,
  jwtSecret: string,
): Promise<AuthUser | null> {
  const token = extractBearerToken(request.headers.authorization)
    ?? (request.cookies?.[AUTH_COOKIE_NAME] || null);
  if (!token) return null;
  return verifyAuthToken(token, jwtSecret);
}

export async function requireAuth(
  request: FastifyRequest,
  reply: FastifyReply,
  jwtSecret: string,
): Promise<AuthUser | null> {
  const token = extractBearerToken(request.headers.authorization)
    ?? (request.cookies?.[AUTH_COOKIE_NAME] || null);
  if (!token) {
    await reply.status(401).send({ detail: "login_required" });
    return null;
  }
  const user = await verifyAuthToken(token, jwtSecret);
  if (!user) {
    await reply.status(401).send({ detail: "login_required" });
    return null;
  }
  return user;
}
