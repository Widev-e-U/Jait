import { afterEach, describe, expect, it, vi } from "vitest";
import { OutlookClient } from "./outlook.js";

const graph = "https://graph.microsoft.com/v1.0/me/messages/draft";
const upload = "https://outlook.office.com/api/v2.0/Users('owner')/Messages('draft')/AttachmentSessions('upload')?authtoken=private";
const bytes = Buffer.alloc(3_200_000);

afterEach(() => vi.unstubAllGlobals());

describe("Outlook attachment upload sessions", () => {
  it("uploads large files in order without sending the Graph credential to the upload host", async () => {
    const fetch = vi.fn<(url: string | URL, init?: RequestInit) => Promise<Response>>()
      .mockResolvedValueOnce(Response.json({ isDraft: true }))
      .mockResolvedValueOnce(Response.json({ uploadUrl: upload }, { status: 201 }))
      .mockResolvedValueOnce(Response.json({ nextExpectedRanges: ["2097152"] }))
      .mockResolvedValueOnce(new Response(null, { status: 201, headers: {
        Location: "https://outlook.office.com/api/v2.0/Users('owner')/Messages('draft')/Attachments('attachment%3D')",
      } }));
    vi.stubGlobal("fetch", fetch);
    await expect(new OutlookClient().addDraftAttachment("graph-token", "draft", "plan.pdf", bytes)).resolves.toEqual({
      id: "attachment=", name: "plan.pdf", size: bytes.length, kind: "fileAttachment",
    });
    expect(fetch).toHaveBeenNthCalledWith(2, `${graph}/attachments/createUploadSession`, expect.objectContaining({
      body: JSON.stringify({ AttachmentItem: { attachmentType: "file", name: "plan.pdf", size: bytes.length } }),
    }));
    const requests = fetch.mock.calls.slice(2);
    expect(requests.map(([url, init]) => [String(url), init?.method, new Headers(init?.headers).get("Content-Range")])).toEqual([
      [upload, "PUT", "bytes 0-2097151/3200000"], [upload, "PUT", "bytes 2097152-3199999/3200000"],
    ]);
    for (const [, init] of requests) {
      expect(new Headers(init?.headers).has("Authorization")).toBe(false);
      expect(init?.redirect).toBe("error");
    }
  });

  it("rejects an unexpected upload origin without following it", async () => {
    const fetch = vi.fn().mockResolvedValueOnce(Response.json({ isDraft: true }))
      .mockResolvedValueOnce(Response.json({ uploadUrl: upload.replace("outlook.office.com", "outlook.office.com.example.test") }));
    vi.stubGlobal("fetch", fetch);
    await expect(new OutlookClient().addDraftAttachment("graph-token", "draft", "plan.pdf", bytes)).rejects.toThrow("unexpected upload endpoint");
    expect(fetch).toHaveBeenCalledTimes(2);
  });

  it("cancels the upload when Outlook reports an unexpected offset", async () => {
    const fetch = vi.fn().mockResolvedValueOnce(Response.json({ isDraft: true }))
      .mockResolvedValueOnce(Response.json({ uploadUrl: upload }))
      .mockResolvedValueOnce(Response.json({ nextExpectedRanges: ["0"] }))
      .mockResolvedValueOnce(new Response(null, { status: 204 }));
    vi.stubGlobal("fetch", fetch);
    await expect(new OutlookClient().addDraftAttachment("graph-token", "draft", "plan.pdf", bytes)).rejects.toThrow("Check the draft's attachments");
    expect(fetch).toHaveBeenNthCalledWith(4, new URL(upload), expect.objectContaining({ method: "DELETE", redirect: "error" }));
    expect(fetch).toHaveBeenCalledTimes(4);
  });
});
