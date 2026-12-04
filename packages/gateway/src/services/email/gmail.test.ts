import { afterEach, describe, expect, it, vi } from "vitest";
import { simpleParser } from "mailparser";
import { GmailClient } from "./gmail.js";

afterEach(() => vi.unstubAllGlobals());

describe("Gmail profile response", () => {
  it.each([{ emailAddress: "owner@example.com" }, {}])("reads the profile email with a missing-field fallback: %j", async (body) => {
    const fetchMock = vi.fn(async () => Response.json(body));
    vi.stubGlobal("fetch", fetchMock);
    expect(await new GmailClient().getProfileEmail("test-token")).toBe("emailAddress" in body ? body.emailAddress : "");
    expect(fetchMock).toHaveBeenCalledWith("https://gmail.googleapis.com/gmail/v1/users/me/profile",
      expect.objectContaining({ headers: { Authorization: "Bearer test-token" } }));
  });
});


it("stores a Gmail draft with Unicode headers and Bcc through the draft endpoint", async () => {
  const fetch = vi.fn(async (_url: string, _init?: RequestInit) => Response.json({ id: "draft-1", message: { id: "message-1" } }));
  vi.stubGlobal("fetch", fetch);
  const saved = await new GmailClient().createDraft("test-token", {
    to: "reviewer@example.test", bcc: "archive@example.test", subject: "Entwurf für Neufeld", body: "Bitte um Prüfung.",
  });
  expect(saved).toEqual({ folder: "drafts", messageId: "message-1" });
  expect(fetch).toHaveBeenCalledExactlyOnceWith("https://gmail.googleapis.com/gmail/v1/users/me/drafts", expect.objectContaining({ method: "POST" }));
  const { message } = JSON.parse(String(fetch.mock.calls[0]?.[1]?.body));
  const parsed = await simpleParser(Buffer.from(message.raw, "base64url"));
  expect(parsed.subject).toBe("Entwurf für Neufeld");
  expect(parsed.bcc).toMatchObject({ text: "archive@example.test" });
  expect(parsed.text?.trim()).toBe("Bitte um Prüfung.");
});
