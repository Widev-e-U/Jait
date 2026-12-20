const SENSITIVE_INPUT_KEY = /(?:^|_)(?:authorization|proxy_authorization|auth|api_?key|apikey|access_?token|refresh_?token|id_?token|client_?secret|password|secret|token|cookie|auth_?token)$/i;
const SENSITIVE_HEADER_FIELD = /(?:^|_)(?:auth|authorization|token|key|secret|cookie)(?:_|$)/i;
const IDENTIFIER_SUFFIX = /(?:^|_)id$/i;

function normalizedInputKey(key: string): string {
  return key.replace(/([a-z])([A-Z])/g, "$1_$2").toLowerCase().replace(/-/g, "_");
}

function isSensitiveHeaderField(normalized: string): boolean {
  return !IDENTIFIER_SUFFIX.test(normalized) && SENSITIVE_HEADER_FIELD.test(normalized);
}

/** Return an audit-safe copy without changing the input used for execution. */
export function redactSensitiveInputForAudit(value: unknown, depth = 0, parentKey = ""): unknown {
  if (depth > 32) return "[redacted]";
  if (Array.isArray(value)) return value.map((item) => redactSensitiveInputForAudit(item, depth + 1, parentKey));
  if (!value || typeof value !== "object") return value;
  const output: Record<string, unknown> = {};
  for (const [key, item] of Object.entries(value as Record<string, unknown>)) {
    const normalized = normalizedInputKey(key);
    const sensitive = isSensitiveUtcpInputKey(key, parentKey === "headers");
    output[key] = sensitive ? "[redacted]" : redactSensitiveInputForAudit(item, depth + 1, normalized);
  }
  return output;
}

export function isSensitiveUtcpInputKey(key: string, headerField = false): boolean {
  const normalized = normalizedInputKey(key);
  return SENSITIVE_INPUT_KEY.test(normalized) || (headerField && isSensitiveHeaderField(normalized));
}
