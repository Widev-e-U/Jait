export interface UserDisplayLineRange {
  startLine: number;
  endLine: number;
}

export type UserDisplaySegment =
  | { type: "text"; text: string }
  | { type: "file"; path: string; name: string; kind?: "file" | "dir"; lineRange?: UserDisplayLineRange }
  | { type: "project"; path: string; name: string }
  | { type: "terminal"; terminalId: string; name: string; projectRoot?: string; lineRange?: UserDisplayLineRange; selectedText?: string }
  | { type: "chat"; sessionId: string; name: string; avatar?: string }
  | { type: "team"; roomId: string; name: string; avatars?: string[] }
  | { type: "skill"; id: string; name: string }
  | { type: "image"; name: string; mimeType: string; data: string }
  | { type: "attachment"; name: string; mimeType: string; data: string };
