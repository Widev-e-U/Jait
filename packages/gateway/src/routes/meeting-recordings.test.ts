import { randomUUID } from "node:crypto";
import Fastify, { type FastifyInstance } from "fastify";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import { createMeetingRecordingApi } from "../../../api-client/src/meeting-recordings.js";
import { migrateDatabase, openDatabase, type SqliteDatabase } from "../db/connection.js";
import { readMeetingConfiguration, saveMeetingConfiguration } from "../meetings/configuration.js";
import { learnFromDictation } from "../meetings/voice-profile.js";
import { MeetingEndpoints, meetingEndpoint } from "../meetings/endpoints.js";
import { signAuthToken } from "../security/http-auth.js";
import { UserSecretService } from "../services/user-secrets.js";
import { UserService } from "../services/users.js";
import { registerMeetingRecordingRoutes } from "./meeting-recordings.js";

const jwtSecret = "meeting-test-private-key";
const settings = { parakeetUrl: "http://127.0.0.1:18170", nemotronUrl: "http://127.0.0.1:18172/v1",
  nemotronModel: "nemotron", obsidianUrl: "http://127.0.0.1:18171", obsidianVault: "Test vault", obsidianToken: "test-token" };

describe("meeting recording routes", () => {
  let sqlite: SqliteDatabase;
  let users: UserService;
  let secrets: UserSecretService;
  let app: FastifyInstance;
  let ownerToken: string;
  let guestToken: string;

  function createApp() {
    const server = Fastify();
    registerMeetingRecordingRoutes(server, jwtSecret, users, secrets, sqlite);
    return server;
  }

  const client = (token = ownerToken) => createMeetingRecordingApi(async (path, init) => {
    const headers = new Headers(init?.headers);
    if (token) headers.set("Authorization", `Bearer ${token}`);
    const method = init?.method as "GET" | "POST" | "PUT" | "PATCH" | "DELETE";
    const result = await app.inject({ method, url: path, headers: Object.fromEntries(headers), payload: init?.body as string | undefined });
    return new Response(result.rawPayload, { status: result.statusCode });
  });

  beforeEach(async () => {
    const database = await openDatabase(":memory:");
    sqlite = database.sqlite;
    migrateDatabase(sqlite);
    users = new UserService(database.db);
    secrets = new UserSecretService(database.db, jwtSecret);
    const owner = users.createUser("meeting-owner", "fake-test-password");
    const guest = users.createUser("guest", "fake-test-password");
    ownerToken = await signAuthToken(owner, jwtSecret);
    guestToken = await signAuthToken(guest, jwtSecret);
    app = createApp();
  });

  afterEach(async () => {
    await app.close();
    sqlite.close();
    vi.unstubAllGlobals();
  });

  it("limits endpoint settings and job data to the owner and keeps the token out of responses", async () => {
    await expect(client("").settings()).rejects.toThrow("401");
    await expect(client(guestToken).settings()).rejects.toThrow("gateway owner");
    await expect(client(guestToken).latest()).rejects.toThrow("gateway owner");
    await expect(client().saveSettings({ ...settings, parakeetUrl: "http://169.254.169.254:81/" })).rejects.toThrow("private IP");
    expect(() => meetingEndpoint("http://local.example:2000")).toThrow();
    expect(() => meetingEndpoint("http://user@127.0.0.1:2000")).toThrow();
    const saved = await client().saveSettings(settings);
    expect(saved).toMatchObject({ configured: true, hasObsidianToken: true });
    expect(saved).not.toHaveProperty("obsidianToken");
    const { obsidianToken: _obsidianToken, ...rest } = settings;
    expect(await client().saveSettings(rest)).toMatchObject({ hasObsidianToken: true });
  });

  it("discovers the saved summary endpoint and applies the private profile only on requested previews", async () => {
    const model = "nvidia/nemotron-3-ultra";
    const api = client();
    await expect(api.saveVoiceProfile("Jakob")).rejects.toThrow("Save a Parakeet URL");
    await api.saveSettings({ ...settings, nemotronModel: model });
    await expect(client(guestToken).saveVoiceProfile("Jakob")).rejects.toThrow("gateway owner");
    await expect(api.saveVoiceProfile("Jakob:")).rejects.toThrow("Invalid speaker name");
    const result = await api.saveVoiceProfile("Jakob");
    expect(result).toMatchObject({ configured: true, dictationVoiceLabel: "Jakob", voiceProfileSamples: 0 });
    expect(result).not.toHaveProperty("voiceProfile");
    const owner = users.findByUsername("meeting-owner")!;
    const configuration = readMeetingConfiguration(secrets, owner.id);
    const vector = Array.from({ length: 16 }, (_, index) => Number(index === 0));
    configuration.voiceProfile = [1, 2, 3].reduce((profile, byte) =>
      learnFromDictation(profile, { model: "a".repeat(64), vector }, Buffer.from([byte])), configuration.voiceProfile!);
    saveMeetingConfiguration(secrets, owner.id, configuration);
    expect(await api.saveVoiceProfile(" Jakob ")).toMatchObject({
      configured: true, dictationVoiceLabel: "Jakob", nemotronModel: model, voiceProfileSamples: 3,
    });
    const external = vi.fn(async (url: string, init: RequestInit) => {
      if (url.endsWith("/models")) return Response.json({ data: [{ id: model }] });
      if (url.endsWith("/chat/completions")) {
        expect(JSON.parse(String(init.body))).toMatchObject({ model, stream: false });
        return Response.json({ choices: [{ message: { content: "## Zusammenfassung\n\nJakob stimmt zu." } }] });
      }
      return Response.json({ segments: [{ start: 0, text: "Ja.", ownerMatch: true }, { start: 5, text: "Nein." }] });
    });
    vi.stubGlobal("fetch", external);
    await expect(client(guestToken).summaryModels()).rejects.toThrow("gateway owner");
    expect(await api.summaryModels()).toEqual([model]);
    expect(await api.preview("AQID", "audio/wav")).toEqual([{ start: 0, text: "Ja." }, { start: 5, text: "Nein." }]);
    expect(await api.preview("AQID", "audio/wav", true)).toEqual([
      { start: 0, text: "Ja.", speaker: "Jakob" }, { start: 5, text: "Nein." },
    ]);
    expect(external).toHaveBeenLastCalledWith(expect.stringMatching(/\/transcribe$/), expect.objectContaining({
      headers: expect.objectContaining({ "x-jait-speaker-reference": expect.any(String) }),
    }));
    const endpoints = new MeetingEndpoints(configuration);
    const transcript = await endpoints.transcribe(Buffer.from([1, 2, 3]), "audio/wav");
    expect(transcript).toBe("[00:00:00] Jakob: Ja.\n[00:00:05] Nein.");
    expect(await endpoints.summarize(transcript)).toContain("Jakob stimmt zu.");
    await api.saveVoiceProfile("");
    expect(await api.settings()).toMatchObject({ configured: true, nemotronModel: model });
    expect(readMeetingConfiguration(secrets, owner.id).voiceProfile).toBeUndefined();
    expect((await api.preview("AQID", "audio/wav", true))[0]).not.toHaveProperty("speaker");
  });

  it("answers live meeting questions from the transcript through the local model", async () => {
    const api = client();
    const input = {
      transcript: "[00:10:40] Speaker: Dann gibt es Situationen, wo wir Produkte von Microsoft nutzen.",
      question: "Was wurde zu Microsoft gesagt?",
      history: [
        { role: "user" as const, content: "Wer spricht gerade?" },
        { role: "assistant" as const, content: "Im Ausschnitt spricht ein unbenannter Speaker." },
      ],
    };
    await expect(api.ask(input)).rejects.toThrow("Complete meeting settings");
    await api.saveSettings(settings);
    await expect(client(guestToken).ask(input)).rejects.toThrow("gateway owner");
    await expect(api.ask({ ...input, transcript: "  " })).rejects.toThrow("Invalid meeting question");
    const external = vi.fn(async (url: string, init: RequestInit) => {
      expect(String(url).endsWith("/chat/completions")).toBe(true);
      const body = JSON.parse(String(init.body));
      expect(body).toMatchObject({ model: "nemotron", stream: false, temperature: 0.3 });
      expect(body.messages[0].content).toContain("live meeting assistant");
      expect(body.messages[1].content).toContain("Microsoft nutzen");
      expect(body.messages.slice(2, 4)).toEqual(input.history);
      expect(body.messages.at(-1)).toEqual({ role: "user", content: input.question });
      return Response.json({ choices: [{ message: { content: "Genannt wurde, dass Microsoft-Produkte mit öffentlicher Adresse genutzt werden." } }] });
    });
    vi.stubGlobal("fetch", external);
    await expect(api.ask(input)).resolves.toEqual({ answer: "Genannt wurde, dass Microsoft-Produkte mit öffentlicher Adresse genutzt werden." });
    expect(external).toHaveBeenCalledTimes(1);
    vi.stubGlobal("fetch", vi.fn(async () => new Response("nope", { status: 503 })));
    await expect(api.ask(input)).rejects.toThrow("could not answer");
  });

  it("stores screenshot attachments and embeds them in the saved meeting note", async () => {
    const api = client();
    await api.saveSettings(settings);
    vi.stubGlobal("fetch", vi.fn(async (url: string) => {
      expect(String(url).endsWith("/chat/completions")).toBe(true);
      return Response.json({ choices: [{ message: { content: "## Summary\n\nShip Friday." } }] });
    }));
    const id = randomUUID();
    const attachmentId = randomUUID();
    const transcript = "[00:00:00] Maya: Ship Friday.";
    await api.create({ id, startedAt: "2026-11-27T08:15:30.000Z", totalBytes: 3, mimeType: "audio/wav" });
    await api.append(id, 0, "AQID");
    await api.submit(id, { complete: true, transcript });
    await vi.waitFor(async () => expect(await api.latest()).toMatchObject({ id, stage: "reviewing" }));
    const input = { id: attachmentId, name: "../screen.png", mimeType: "image/png", data: Buffer.from([1, 2, 3]).toString("base64") };
    await expect(client(guestToken).addAttachments(id, [input])).rejects.toThrow("gateway owner");
    await expect(api.addAttachments(id, [{ ...input, mimeType: "text/plain" }])).rejects.toThrow("Invalid meeting attachment");
    await expect(api.addAttachments(id, [input])).resolves.toEqual([
      { id: attachmentId, name: "screen.png", mimeType: "image/png", size: 3 },
    ]);
    const fetched = await app.inject({ method: "GET", url: `/api/meeting-recordings/notes/${id}/attachments/${attachmentId}`,
      headers: { authorization: `Bearer ${ownerToken}` } });
    expect(fetched.statusCode).toBe(200);
    expect(fetched.headers["content-type"]).toContain("image/png");
    expect([...new Uint8Array(await new Response(fetched.rawPayload).arrayBuffer())]).toEqual([1, 2, 3]);
    const guestFetch = await app.inject({ method: "GET", url: `/api/meeting-recordings/notes/${id}/attachments/${attachmentId}`,
      headers: { authorization: `Bearer ${guestToken}` } });
    expect(guestFetch.statusCode).toBe(403);
    await expect(api.removeAttachment(id, attachmentId)).resolves.toEqual({ ok: true });
    await expect(api.removeAttachment(id, attachmentId)).resolves.toEqual({ ok: true });
    const missing = await app.inject({ method: "GET", url: `/api/meeting-recordings/notes/${id}/attachments/${attachmentId}`,
      headers: { authorization: `Bearer ${ownerToken}` } });
    expect(missing.statusCode).toBe(404);
    await expect(api.addAttachments(id, [input])).resolves.toHaveLength(1);
    await api.save(id, transcript);
    await vi.waitFor(async () => expect(await api.latest()).toMatchObject({ id, stage: "complete" }));
    const note = await api.note(id);
    expect(note.markdown).toContain("## Screenshots");
    expect(note.markdown).toContain(`![screen.png](attachments/${attachmentId})`);
  });

  it("collects only clearly different voices and removes the sample after naming", async () => {
    const api = client();
    const owner = users.findByUsername("meeting-owner")!;
    await api.saveSettings({ ...settings, dictationVoiceLabel: "Jakob" });
    await expect(api.setMeetingVoiceCollection(true)).rejects.toThrow("Train your own voice profile");
    const configuration = readMeetingConfiguration(secrets, owner.id);
    function vector(axis: number) {
      return Array.from({ length: 16 }, (_, index) => Number(index === axis));
    }
    const model = "a".repeat(64);
    let profile = configuration.voiceProfile!;
    for (const sample of ["one", "two", "three"]) {
      profile = learnFromDictation(profile, { model, vector: vector(0) }, Buffer.from(sample));
    }
    saveMeetingConfiguration(secrets, owner.id, { ...configuration, voiceProfile: profile });
    await expect(api.setMeetingVoiceCollection(true)).resolves.toMatchObject({ learnMeetingVoices: true, configured: true });
    await expect(client(guestToken).voiceProfiles()).rejects.toThrow("gateway owner");
    const pcm = Buffer.alloc(128_000).toString("base64");
    const guest = { model, vector: vector(1) };
    const self = { model, vector: vector(0) };
    const external = vi.fn(async (url: string, init: RequestInit) => {
      if (url.endsWith("/speaker-candidates")) {
        expect(init.headers).toMatchObject({ "x-jait-speaker-model": model });
        expect(init.body).toEqual(Buffer.from([1, 2, 3]));
        return Response.json([
          { embeddings: [self, self], pcm, start: 5 },
          { embeddings: [guest], pcm, start: 10 },
          { embeddings: [guest, self], pcm, start: 15 },
          { embeddings: [guest, guest], pcm, start: 20 },
          { embeddings: [guest, guest], pcm, start: 30 },
        ]);
      }
      if (url.endsWith("/chat/completions")) return Response.json({ choices: [{ message: { content: "Summary" } }] });
      return new Response(null, { status: 204 });
    });
    vi.stubGlobal("fetch", external);
    const startedAt = "2026-11-27T08:15:30.000Z";
    async function record() {
      const id = randomUUID();
      await api.create({ id, startedAt, totalBytes: 3, mimeType: "audio/wav" });
      await api.append(id, 0, "AQID");
      await api.submit(id, { complete: true, transcript: "Meeting", autoSave: true });
      await vi.waitFor(async () => expect(await api.latest()).toMatchObject({ id, stage: "complete" }));
      // Bun's SQLite returns null for a missing row; the Vitest shim returns undefined.
      expect(sqlite.prepare("SELECT audio FROM meeting_recording_chunks WHERE recording_id = ?").get(id) ?? undefined).toBeUndefined();
    }
    await record();
    const voices = await api.voiceProfiles();
    expect(voices).toEqual([{ id: expect.any(String), name: null, recordedAt: startedAt, start: 20 }]);
    const id = voices[0]!.id;
    const clip = await api.voiceSample(id);
    const wav = Buffer.from(await clip.arrayBuffer());
    expect(wav.length).toBe(128_044);
    expect(wav.subarray(0, 4).toString()).toBe("RIFF");
    await expect(client(guestToken).voiceSample(id)).rejects.toThrow("gateway owner");
    await api.nameVoice(id, "Maya");
    await expect(api.voiceSample(id)).rejects.toThrow("Voice sample not found");
    await record();
    expect(await api.voiceProfiles()).toEqual([{ id, name: "Maya", recordedAt: startedAt, start: 20 }]);
    await api.deleteVoice(id);
    expect(await api.voiceProfiles()).toEqual([]);
    await api.setMeetingVoiceCollection(false);
    await record();
    expect(await api.voiceProfiles()).toEqual([]);
    expect(external.mock.calls.filter(([url]) => url.endsWith("/speaker-candidates"))).toHaveLength(2);
  });

  it("resumes chunk upload after restart and retries a failed Memory write without reprocessing", async () => {
    const external = vi.fn(async (url: string, init: RequestInit) => {
      expect(init.redirect).toBe("error");
      if (url.endsWith("/transcribe")) return Response.json({ segments: [{ start: 81.8, text: "Ship on Friday." }] });
      if (url.endsWith("/chat/completions")) return Response.json({ choices: [{ message: { content: "## Decisions\n\nShip on Friday." } }] });
      throw new Error(`Unexpected outbound request: ${url}`);
    });
    vi.stubGlobal("fetch", external);
    const api = client();
    const { parakeetUrl, nemotronUrl, nemotronModel } = settings;
    expect(await api.saveSettings({ parakeetUrl, nemotronUrl, nemotronModel })).toMatchObject({ configured: true, hasObsidianToken: false });
    const id = randomUUID();
    const create = { id, startedAt: "2026-11-27T08:15:30.000Z", totalBytes: 3, mimeType: "audio/webm;codecs=opus" };
    expect((await api.create(create)).stage).toBe("uploading");
    await expect(api.create({ ...create, id: randomUUID() })).rejects.toThrow("already pending");
    await expect(api.append(id, 1, "AQID")).rejects.toThrow("offset");
    await expect(api.submit(id)).rejects.toThrow("incomplete");
    await api.append(id, 0, "AQID");
    await app.close();
    app = createApp();
    expect((await api.create(create)).uploadedBytes).toBe(3);
    expect((await api.append(id, 0, "AQID")).uploadedBytes).toBe(3);
    sqlite.exec("CREATE TRIGGER reject_meeting_note BEFORE INSERT ON meeting_notes BEGIN SELECT RAISE(ABORT, 'fixture write failure'); END");
    await api.submit(id);
    await vi.waitFor(async () => expect(await api.latest()).toMatchObject({ stage: "failed", error: "Jait Memory could not save the note." }));
    expect(await api.notes()).toEqual([]);
    sqlite.exec("DROP TRIGGER reject_meeting_note");
    await app.close();
    app = createApp();
    await api.retry(id);
    await vi.waitFor(async () => expect((await api.latest())?.stage).toBe("complete"));
    expect(external.mock.calls.filter(([url]) => url.endsWith("/transcribe"))).toHaveLength(1);
    expect(external.mock.calls.filter(([url]) => url.endsWith("/chat/completions"))).toHaveLength(1);
    expect(external).toHaveBeenCalledTimes(2);
    const path = `Meetings/2026/11/2026-11-27 Meeting ${id}.md`;
    expect(await api.latest()).toMatchObject({ notePath: path, noteUrl: `/memory?meeting=${id}` });
    expect(await api.notes()).toEqual([{ id, path, startedAt: create.startedAt }]);
    const note = await api.note(id);
    expect(note.markdown).toContain("## Decisions");
    expect(note.markdown).toContain("[00:01:21] Ship on Friday.");
    await expect(client(guestToken).notes()).rejects.toThrow("gateway owner");
    await expect(client(guestToken).note(id)).rejects.toThrow("gateway owner");
    await expect(client(guestToken).updateNote(id, "# Private", note.revision)).rejects.toThrow("gateway owner");
    expect(await api.updateNote(id, "# Edited", note.revision)).toEqual({ revision: 2 });
    await expect(api.updateNote(id, "# Stale", note.revision)).rejects.toThrow("This note changed");
    expect(await api.note(id)).toMatchObject({ markdown: "# Edited", revision: 2 });
    expect(sqlite.prepare("SELECT transcript, summary FROM meeting_recordings WHERE id = ?").get(id)).toEqual({ transcript: null, summary: null });
    sqlite.prepare("DELETE FROM meeting_recordings WHERE id = ?").run(id);
    expect(await api.note(id)).toMatchObject({ markdown: "# Edited" });
    await expect(api.create(create)).rejects.toThrow();
  });

  it.each([true, false])("keeps live edits for review before saving to Memory (complete draft: %s)", async (complete) => {
    const external = vi.fn(async (url: string, init: RequestInit) => {
      if (url.endsWith("/transcribe")) {
        return Response.json({ segments: [{ start: 4.8, text: "Send the manual tomorrow." }] });
      }
      if (url.endsWith("/chat/completions")) {
        expect(init.body).toContain("Maya: I’ll send the revised manual on Thursday.");
        return Response.json({ choices: [{ message: { content: "## Action items\n\nMaya will send the manual on Thursday." } }] });
      }
      return new Response(null, { status: 204 });
    });
    vi.stubGlobal("fetch", external);
    const api = client();
    await api.saveSettings(settings);
    await expect(client(guestToken).preview("AQID", "audio/wav")).rejects.toThrow("gateway owner");
    await expect(api.preview("AQID", "audio/mp4")).rejects.toThrow("Invalid preview audio");
    expect(await api.preview("AQID", "audio/wav")).toEqual([{ start: 4.8, text: "Send the manual tomorrow." }]);
    const id = randomUUID();
    const transcript = "[00:00:04] Maya: I’ll send the revised manual on Thursday.";
    await api.create({ id, startedAt: "2026-11-27T08:15:30.000Z", totalBytes: 3, mimeType: "audio/aac" });
    await api.append(id, 0, "AQID");
    await expect(api.save(id, transcript)).rejects.toThrow("not ready");
    await api.submit(id, { complete, transcript });
    await vi.waitFor(async () => expect((await api.latest())?.stage).toBe("reviewing"));
    const expected = complete ? transcript : `[00:00:04] Send the manual tomorrow.\n\nLive edits and speaker assignments\n${transcript}`;
    expect((await api.latest())?.transcript).toBe(expected);
    expect(external.mock.calls).toHaveLength(complete ? 1 : 2);
    await app.close();
    app = createApp();
    expect((await api.latest())?.transcript).toBe(expected);
    await api.save(id, transcript);
    await vi.waitFor(async () => expect((await api.latest())?.stage).toBe("complete"));
    expect((await api.note(id)).markdown).toContain(transcript);
    expect((await api.latest())?.transcript).toBeUndefined();
  });

  it.each([true, false])("saves automatically after stop with complete=%s", async (complete) => {
    const external = vi.fn(async (url: string, init: RequestInit) => {
      if (url.endsWith("/transcribe")) {
        if (external.mock.calls.filter(([called]) => called.endsWith("/transcribe")).length === 1) {
          return new Response(null, { status: 503 });
        }
        return Response.json({ segments: [{ start: 2, text: "Recovered speech." }] });
      }
      if (url.endsWith("/chat/completions")) {
        expect(init.body).toContain("Maya: Take the minutes.");
        return Response.json({ choices: [{ message: { content: "## Summary\n\nMaya offered to take the minutes." } }] });
      }
      return new Response(null, { status: 204 });
    });
    vi.stubGlobal("fetch", external);
    const api = client();
    await api.saveSettings(settings);
    const id = randomUUID();
    const transcript = "[00:00:01] Maya: Take the minutes.";
    await api.create({ id, startedAt: "2026-11-27T08:15:30.000Z", totalBytes: 3, mimeType: "audio/aac" });
    await api.append(id, 0, "AQID");
    await api.submit(id, { complete, transcript, autoSave: true });
    if (!complete) {
      await vi.waitFor(async () => expect((await api.latest())?.stage).toBe("failed"));
      await app.close();
      app = createApp();
      await api.retry(id);
    }
    await vi.waitFor(async () => expect((await api.latest())?.stage).toBe("complete"));
    expect(external.mock.calls.filter(([url]) => url.endsWith("/transcribe"))).toHaveLength(complete ? 0 : 2);
    const note = await api.note(id);
    expect(note.markdown).toContain(transcript);
    if (!complete) expect(note.markdown).toContain("[00:00:02] Recovered speech.");
    expect(note.path).toBe(`Meetings/2026/11/2026-11-27 Meeting ${id}.md`);
  });
});
