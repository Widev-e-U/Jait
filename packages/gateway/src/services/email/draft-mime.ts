import nodemailer from "nodemailer";
import type { DraftMessageInput } from "./types.js";

/** Serialize a draft locally using Nodemailer's in-memory stream transport. */
export async function serializeDraft(
  input: DraftMessageInput,
  from?: { name: string; address: string },
): Promise<Buffer> {
  const composer = nodemailer.createTransport({
    streamTransport: true,
    buffer: true,
    newline: "windows",
    disableFileAccess: true,
    disableUrlAccess: true,
  });
  const result = await composer.sendMail({
    from,
    to: input.to || undefined,
    cc: input.cc,
    bcc: input.bcc,
    subject: input.subject,
    ...(input.html ? { html: input.body } : { text: input.body }),
  });
  if (!Buffer.isBuffer(result.message)) throw new Error("Draft MIME was not buffered.");
  return result.message;
}
