import Fastify from "fastify";
import { describe, expect, it, vi } from "vitest";
import { loadConfig } from "../config.js";
import { migrateDatabase, openDatabase } from "../db/index.js";
import { signAuthToken } from "../security/http-auth.js";
import { registerAuthRoutes } from "./auth.js";
import { UserService } from "../services/users.js";

async function authHeader(jwtSecret: string, userId: string) {
  const token = await signAuthToken({ id: userId, username: "tester" }, jwtSecret);
  return { authorization: `Bearer ${token}` };
}

describe("auth settings routes", () => {
  it("persists project picker location and the default chat runtime mode", async () => {
    const { db, sqlite } = await openDatabase(":memory:");
    migrateDatabase(sqlite);

    const config = { ...loadConfig(), jwtSecret: "test-jwt-secret", logLevel: "silent" };
    const users = new UserService(db);
    const user = users.createUser("tester", "password123");
    const app = Fastify();

    registerAuthRoutes(app, config, users);

    const headers = await authHeader(config.jwtSecret, user.id);
    const defaults = await app.inject({ method: "GET", url: "/api/auth/settings", headers });
    expect(defaults.json().default_chat_runtime_mode).toBe("supervised");
    expect(defaults.json().default_agent_sandbox).toBe(false);

    const patchResponse = await app.inject({
      method: "PATCH",
      url: "/api/auth/settings",
      headers,
      payload: {
        api_keys: { openai: "test-key" },
        default_chat_runtime_mode: "full-access",
        default_agent_sandbox: true,
        project_picker_path: "/tmp/project",
        project_picker_node_id: "gateway",
      },
    });

    expect(patchResponse.statusCode).toBe(200);
    expect(patchResponse.json()).toMatchObject({
      api_keys: { openai: "test-key" },
      default_chat_runtime_mode: "full-access",
      default_agent_sandbox: true,
      project_picker_path: "/tmp/project",
      project_picker_node_id: "gateway",
    });

    const invalid = await app.inject({
      method: "PATCH",
      url: "/api/auth/settings",
      headers,
      payload: { default_chat_runtime_mode: "unknown", default_agent_sandbox: "yes" },
    });
    expect(invalid.json().default_chat_runtime_mode).toBe("full-access");
    expect(invalid.json().default_agent_sandbox).toBe(true);

    const getResponse = await app.inject({
      method: "GET",
      url: "/api/auth/settings",
      headers,
    });

    expect(getResponse.statusCode).toBe(200);
    expect(getResponse.json()).toMatchObject({
      default_chat_runtime_mode: "full-access",
      default_agent_sandbox: true,
      project_picker_path: "/tmp/project",
      project_picker_node_id: "gateway",
    });

    const clearKeys = await app.inject({
      method: "PATCH",
      url: "/api/auth/settings",
      headers,
      payload: { api_keys: [] },
    });
    expect(clearKeys.statusCode).toBe(200);
    expect(clearKeys.json().api_keys).toEqual({});
    expect(users.getSettings(user.id).apiKeys).toEqual({});

    await app.close();
    sqlite.close();
  });

  it("prepares Auto routing when the user selects Auto or reloads Auto settings", async () => {
    const { db, sqlite } = await openDatabase(":memory:");
    migrateDatabase(sqlite);
    const config = { ...loadConfig(), jwtSecret: "test-jwt-secret", logLevel: "silent" };
    const users = new UserService(db);
    const user = users.createUser("tester", "password123");
    const warmAuto = vi.fn();
    const app = Fastify();
    registerAuthRoutes(app, config, users, undefined, warmAuto);
    try {
      const headers = await authHeader(config.jwtSecret, user.id);
      const url = "/api/auth/settings";
      expect((await app.inject({ method: "GET", url, headers })).statusCode).toBe(200);
      expect(warmAuto).not.toHaveBeenCalled();
      const apiKeys = { JEV_API_KEY: "local-test-key" };
      const select = await app.inject({ method: "PATCH", url, headers, payload: { chat_provider: "auto", api_keys: apiKeys } });
      expect(select.statusCode).toBe(200);
      expect(warmAuto).toHaveBeenCalledWith(user.id, apiKeys);
      expect((await app.inject({ method: "GET", url, headers })).statusCode).toBe(200);
      expect(warmAuto).toHaveBeenCalledTimes(2);
    } finally {
      await app.close();
      sqlite.close();
    }
  });
});
