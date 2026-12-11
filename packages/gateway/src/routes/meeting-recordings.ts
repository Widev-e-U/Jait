import type { FastifyInstance, FastifyRequest } from "fastify";
import { z } from "zod";
import { MEETING_ASK_HISTORY_MAX_MESSAGES, MEETING_ASK_MESSAGE_MAX_LENGTH, MEETING_ASK_QUESTION_MAX_LENGTH, MEETING_ASK_TRANSCRIPT_MAX_LENGTH, MEETING_ATTACHMENTS_MAX_BYTES, MEETING_ATTACHMENTS_MAX_COUNT, MEETING_ATTACHMENT_MAX_BYTES, MEETING_LIVE_DRAFT_MAX_LENGTH, MEETING_MAX_BYTES, MEETING_NOTE_BODY_LIMIT, MEETING_TRANSCRIPT_MAX_LENGTH, MEETING_UPLOAD_CHUNK } from "@jait/shared";
import type { SqliteDatabase } from "../db/sqlite-shim.js";
import { requireAuth } from "../security/http-auth.js";
import type { UserService } from "../services/users.js";
import type { UserSecretService } from "../services/user-secrets.js";
import { MeetingEndpoints, meetingServices } from "../meetings/endpoints.js";
import { meetingSettingsSchema, meetingSetup, patchMeetingConfiguration, readMeetingConfiguration, voiceLabel } from "../meetings/configuration.js";
import { ParticipantVoices } from "../meetings/participant-voices.js";
import { MeetingNotes, meetingNoteEdit } from "../meetings/notes.js";
import { MeetingJobs } from "../meetings/jobs.js";

const jobId = z.string().uuid();
const createSchema = z.object({
  id: jobId, startedAt: z.string().datetime(), totalBytes: z.number().int().min(1).max(MEETING_MAX_BYTES),
  mimeType: z.string().regex(/^audio\/(webm|ogg|mp4|wav|aac|mpeg)(;codecs=[a-z0-9., -]+)?$/i).max(100),
});
const transcript = z.string().max(MEETING_TRANSCRIPT_MAX_LENGTH);
const reviewSchema = z.object({ autoSave: z.boolean().optional(), complete: z.boolean(), transcript: z.string().max(MEETING_LIVE_DRAFT_MAX_LENGTH) });
const previewSchema = z.object({
  audio: z.string().min(4).max(Math.ceil(MEETING_UPLOAD_CHUNK / 3) * 4).regex(/^[A-Za-z0-9+/]+={0,2}$/),
  mimeType: z.enum(["audio/wav", "audio/aac"]),
  identifySpeaker: z.boolean().optional(),
});
const askSchema = z.object({
  transcript: z.string().trim().min(1).max(MEETING_ASK_TRANSCRIPT_MAX_LENGTH),
  question: z.string().trim().min(1).max(MEETING_ASK_QUESTION_MAX_LENGTH),
  history: z.array(z.object({
    role: z.enum(["user", "assistant"]),
    content: z.string().min(1).max(MEETING_ASK_MESSAGE_MAX_LENGTH),
  }).strict()).max(MEETING_ASK_HISTORY_MAX_MESSAGES),
}).strict();
const attachmentsSchema = z.object({
  attachments: z.array(z.object({
    id: jobId,
    name: z.string().min(1).max(500),
    mimeType: z.enum(["image/png", "image/jpeg", "image/gif", "image/webp"]),
    data: z.string().min(4).max(Math.ceil(MEETING_ATTACHMENT_MAX_BYTES / 3) * 4).regex(/^[A-Za-z0-9+/]+={0,2}$/),
  }).strict()).min(1).max(MEETING_ATTACHMENTS_MAX_COUNT),
}).strict();
const chunkSchema = z.object({
  offset: z.number().int().min(0).max(MEETING_MAX_BYTES),
  audio: z.string().min(4).max(Math.ceil(MEETING_UPLOAD_CHUNK / 3) * 4).regex(/^[A-Za-z0-9+/]+={0,2}$/),
});
const prefix = "/api/meeting-recordings";

export function registerMeetingRecordingRoutes(app: FastifyInstance, jwtSecret: string, users: UserService, secrets: UserSecretService, sqlite: SqliteDatabase) {
  const read = (userId: string) => readMeetingConfiguration(secrets, userId);
  const voices = new ParticipantVoices(secrets);
  const jobs = new MeetingJobs(sqlite, read, voices);
  const notes = new MeetingNotes(sqlite);
  let testing = false;
  let previewing = false;
  let asking = false;
  app.addHook("onReady", async () => { jobs.start(); });
  app.addHook("onClose", async () => { await jobs.close(); });
  void app.register(async (routes) => {
    const ownerByRequest = new WeakMap<FastifyRequest, string>();
    routes.addHook("onRequest", async (request, reply) => {
      const user = await requireAuth(request, reply, jwtSecret);
      if (!user) return;
      if (!users.isOwner(user.id)) return reply.code(403).send({ error: "Only the gateway owner can configure or use meeting recording." });
      ownerByRequest.set(request, user.id);
    });
    const owner = (request: FastifyRequest) => ownerByRequest.get(request)!;

    routes.get("/speaker-profiles", async (request, reply) => {
      reply.header("Cache-Control", "no-store");
      return voices.list(owner(request));
    });
    routes.put("/speaker-profiles/collection", { bodyLimit: 256 }, async (request, reply) => {
      const userId = owner(request);
      const parsed = z.object({ enabled: z.boolean() }).strict().safeParse(request.body);
      if (!parsed.success) return reply.code(400).send({ error: "Invalid voice collection setting." });
      const result = patchMeetingConfiguration(secrets, userId, { learnMeetingVoices: parsed.data.enabled });
      return "error" in result ? reply.code(result.status).send({ error: result.error }) : result.setup;
    });
    routes.get<{ Params: { id: string } }>("/speaker-profiles/:id/sample", async (request, reply) => {
      const sample = jobId.safeParse(request.params.id).success && voices.sample(owner(request), request.params.id);
      if (!sample) return reply.code(404).send({ error: "Voice sample not found." });
      return reply.header("Cache-Control", "no-store").type("audio/wav").send(sample);
    });
    routes.patch<{ Params: { id: string } }>("/speaker-profiles/:id", { bodyLimit: 1024 }, async (request, reply) => {
      const parsed = z.object({ name: voiceLabel.min(1) }).strict().safeParse(request.body);
      if (!parsed.success) return reply.code(400).send({ error: "Enter a valid speaker name." });
      if (!jobId.safeParse(request.params.id).success || !voices.update(owner(request), request.params.id, parsed.data.name)) {
        return reply.code(404).send({ error: "Voice profile not found." });
      }
      return { ok: true };
    });
    routes.delete<{ Params: { id: string } }>("/speaker-profiles/:id", async (request, reply) => {
      if (!jobId.safeParse(request.params.id).success || !voices.update(owner(request), request.params.id)) {
        return reply.code(404).send({ error: "Voice profile not found." });
      }
      return { ok: true };
    });

    routes.get("/settings", async (request) => meetingSetup(read(owner(request))));
    routes.put("/settings", { bodyLimit: 8192 }, async (request, reply) => {
      const userId = owner(request);
      const parsed = meetingSettingsSchema.safeParse(request.body);
      if (!parsed.success) return reply.code(400).send({ error: "Invalid meeting settings." });
      const result = patchMeetingConfiguration(secrets, userId, parsed.data);
      return "error" in result ? reply.code(result.status).send({ error: result.error }) : result.setup;
    });
    routes.patch("/settings", { bodyLimit: 1024 }, async (request, reply) => {
      const parsed = z.object({ dictationVoiceLabel: voiceLabel }).strict().safeParse(request.body);
      if (!parsed.success) return reply.code(400).send({ error: "Invalid speaker name." });
      const result = patchMeetingConfiguration(secrets, owner(request), parsed.data);
      return "error" in result ? reply.code(result.status).send({ error: result.error }) : result.setup;
    });
    routes.get("/summary-models", async (request, reply) => {
      const configuration = read(owner(request));
      if (!configuration.nemotronUrl) return reply.code(409).send({ error: "Save the Nemotron URL first." });
      try {
        return await new MeetingEndpoints(configuration).summaryModels();
      } catch {
        return reply.code(502).send({ error: "Could not load models from the saved Nemotron URL." });
      }
    });
    routes.post("/test", { bodyLimit: 4096 }, async (request, reply) => {
      const configuration = read(owner(request));
      if (!meetingSetup(configuration).configured) return reply.code(409).send({ error: "Complete and save meeting settings first." });
      if (testing) return reply.code(409).send({ error: "A connection test is already running." });
      testing = true;
      try {
        return await Promise.all(meetingServices.map(async service => {
          try {
            await new MeetingEndpoints(configuration).test(service);
            return { service, ok: true };
          } catch {
            return { service, ok: false };
          }
        }));
      } finally { testing = false; }
    });
    routes.post("/preview", { bodyLimit: 710_000 }, async (request, reply) => {
      const configuration = read(owner(request));
      if (!meetingSetup(configuration).configured) return reply.code(409).send({ error: "Complete meeting settings first." });
      const parsed = previewSchema.safeParse(request.body);
      if (!parsed.success || parsed.data.audio.length % 4 !== 0) return reply.code(400).send({ error: "Invalid preview audio." });
      if (previewing) return reply.code(429).send({ error: "Parakeet is processing another preview." });
      previewing = true;
      try {
        const bytes = Buffer.from(parsed.data.audio, "base64");
        if (bytes.length > MEETING_UPLOAD_CHUNK) return reply.code(400).send({ error: "Invalid preview audio." });
        return await new MeetingEndpoints(configuration).preview(bytes, parsed.data.mimeType, parsed.data.identifySpeaker === true);
      } catch {
        return reply.code(502).send({ error: "Parakeet could not transcribe this preview." });
      } finally {
        previewing = false;
      }
    });

    routes.post("/ask", { bodyLimit: MEETING_ASK_TRANSCRIPT_MAX_LENGTH * 6 + 65_536 }, async (request, reply) => {
      const configuration = read(owner(request));
      if (!meetingSetup(configuration).configured) return reply.code(409).send({ error: "Complete meeting settings first." });
      const parsed = askSchema.safeParse(request.body);
      if (!parsed.success) return reply.code(400).send({ error: "Invalid meeting question." });
      if (asking) return reply.code(409).send({ error: "A meeting question is already running." });
      asking = true;
      try {
        const { transcript, question, history } = parsed.data;
        return { answer: await new MeetingEndpoints(configuration).ask(transcript, history, question) };
      } catch {
        return reply.code(502).send({ error: "The local meeting model could not answer that question." });
      } finally { asking = false; }
    });

    routes.get("/notes", async (request, reply) => {
      reply.header("Cache-Control", "no-store");
      return notes.list(owner(request));
    });
    routes.get<{ Params: { id: string } }>("/notes/:id", async (request, reply) => {
      reply.header("Cache-Control", "no-store");
      const { id } = request.params;
      const note = jobId.safeParse(id).success && notes.read(owner(request), id);
      return note || reply.code(404).send({ error: "Meeting note not found." });
    });
    routes.get<{ Params: { id: string; attachmentId: string } }>("/notes/:id/attachments/:attachmentId", async (request, reply) => {
      const { id, attachmentId } = request.params;
      const found = jobId.safeParse(id).success && jobId.safeParse(attachmentId).success
        && jobs.attachment(owner(request), id, attachmentId);
      if (!found) return reply.code(404).send({ error: "Meeting attachment not found." });
      return reply.header("Cache-Control", "private, max-age=31536000, immutable").type(found.mimeType).send(found.data);
    });
    routes.put<{ Params: { id: string } }>("/notes/:id", { bodyLimit: MEETING_NOTE_BODY_LIMIT }, async (request, reply) => {
      const parsed = meetingNoteEdit.safeParse(request.body);
      const { id } = request.params;
      if (!parsed.success || !jobId.safeParse(id).success) return reply.code(400).send({ error: "Invalid meeting note." });
      const result = notes.update(owner(request), id, parsed.data);
      return result ?? reply.code(409).send({ error: "This note changed. Copy your edits before reloading the note." });
    });

    routes.get("/jobs", async (request) => jobs.get(owner(request)));
    routes.post("/jobs", { bodyLimit: 4096 }, async (request, reply) => {
      const userId = owner(request);
      const parsed = createSchema.safeParse(request.body);
      if (!parsed.success) return reply.code(400).send({ error: "Invalid recording." });
      if (!meetingSetup(read(userId)).configured) return reply.code(409).send({ error: "Complete meeting settings first." });
      return jobs.create(userId, parsed.data) ?? reply.code(409).send({ error: "A recording is already pending." });
    });
    routes.put<{ Params: { id: string } }>("/jobs/:id/audio", { bodyLimit: 710_000 }, async (request, reply) => {
      const userId = owner(request);
      const parsed = chunkSchema.safeParse(request.body);
      if (!parsed.success || !jobId.safeParse(request.params.id).success || parsed.data.audio.length % 4 !== 0) {
        return reply.code(400).send({ error: "Invalid audio chunk." });
      }
      return jobs.append(userId, request.params.id, parsed.data.offset, Buffer.from(parsed.data.audio, "base64"))
        ?? reply.code(409).send({ error: "The recording cannot accept audio at this offset." });
    });
    for (const action of ["submit", "retry"] as const) {
      routes.post<{ Params: { id: string } }>(`/jobs/:id/${action}`, { bodyLimit: MEETING_LIVE_DRAFT_MAX_LENGTH * 6 + 4096 }, async (request, reply) => {
        const userId = owner(request);
        if (!meetingSetup(read(userId)).configured) return reply.code(409).send({ error: "Complete meeting settings first." });
        const review = action === "submit" && request.body !== undefined ? reviewSchema.safeParse(request.body) : undefined;
        if (review && !review.success) return reply.code(400).send({ error: "Invalid meeting transcript draft." });
        return jobs.submit(userId, request.params.id, action === "retry", review?.data)
          ?? reply.code(409).send({ error: "The recording upload is incomplete or missing." });
      });
    }
    routes.post<{ Params: { id: string } }>("/jobs/:id/save", { bodyLimit: MEETING_TRANSCRIPT_MAX_LENGTH * 6 + 4096 }, async (request, reply) => {
      const userId = owner(request);
      if (!meetingSetup(read(userId)).configured) return reply.code(409).send({ error: "Complete meeting settings first." });
      const parsed = z.object({ transcript }).safeParse(request.body);
      if (!parsed.success) return reply.code(400).send({ error: "Invalid meeting transcript." });
      return jobs.save(userId, request.params.id, parsed.data.transcript)
        ?? reply.code(409).send({ error: "The recording is not ready for review." });
    });
    routes.post<{ Params: { id: string } }>("/jobs/:id/attachments", { bodyLimit: MEETING_ATTACHMENTS_MAX_BYTES * 2 + 65_536 }, async (request, reply) => {
      const userId = owner(request);
      const parsed = attachmentsSchema.safeParse(request.body);
      if (!parsed.success || !jobId.safeParse(request.params.id).success) {
        return reply.code(400).send({ error: "Invalid meeting attachment." });
      }
      return jobs.addAttachments(userId, request.params.id, parsed.data.attachments)
        ?? reply.code(409).send({ error: "This meeting cannot accept those attachments." });
    });
    routes.delete<{ Params: { id: string; attachmentId: string } }>("/jobs/:id/attachments/:attachmentId", async (request, reply) => {
      const { id, attachmentId } = request.params;
      if (!jobId.safeParse(id).success || !jobId.safeParse(attachmentId).success
        || !jobs.removeAttachment(owner(request), id, attachmentId)) {
        return reply.code(409).send({ error: "This attachment cannot be removed." });
      }
      return { ok: true };
    });
    routes.delete<{ Params: { id: string } }>("/jobs/:id", async (request, reply) => {
      return jobs.discard(owner(request), request.params.id)
        ? { ok: true } : reply.code(409).send({ error: "This recording cannot be discarded." });
    });
  }, { prefix });
}
