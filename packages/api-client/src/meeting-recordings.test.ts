import { expect, it, vi } from "vitest";
import { createMeetingRecordingApi } from "./meeting-recordings.js";

it("tests recording services and discards only the encoded job", async () => {
  const request = vi.fn()
    .mockResolvedValueOnce(Response.json([{ service: "speech", ok: true }]))
    .mockResolvedValueOnce(Response.json({ ok: true }));
  const api = createMeetingRecordingApi(request);
  expect(await api.test()).toEqual([{ service: "speech", ok: true }]);
  expect(await api.discard("a/b")).toEqual({ ok: true });
  expect(request).toHaveBeenNthCalledWith(1, "/api/meeting-recordings/test", expect.objectContaining({ method: "POST" }));
  expect(request).toHaveBeenNthCalledWith(2, "/api/meeting-recordings/jobs/a%2Fb", expect.objectContaining({ method: "DELETE" }));
});

it("reports the status when the gateway returns a non-JSON error", async () => {
  const api = createMeetingRecordingApi(async () => new Response("offline", { status: 503 }));
  await expect(api.test()).rejects.toThrow("Meeting recording request failed (503).");
});
