import { describe, expect, it } from "vitest";
import { jaitDestinationHref, listJaitDestinations, matchJaitDestination, resolveJaitDestination } from "./jait-destinations.js";
import { safeNotificationLink } from "./notifications.js";

describe("Jait destinations", () => {
  it("round-trips each catalog entry as an internal navigation link", () => {
    for (const destination of listJaitDestinations()) {
      const parameters = Object.fromEntries(Object.keys(destination.parameters).map(key => [key, `id for ${key}?#&`]));
      const href = resolveJaitDestination(destination.id, parameters);
      expect(href).not.toBeNull();
      expect(safeNotificationLink(href)).toBe(href);
      expect(matchJaitDestination(destination.id, new URL(href!, "https://jait.test"))).toEqual(parameters);
    }
  });

  it("rejects unknown destinations, unexpected keys, and ambiguous URL parameters", () => {
    expect(resolveJaitDestination("__proto__", {})).toBeNull();
    expect(resolveJaitDestination("email.signature", {})).toBeNull();
    expect(resolveJaitDestination("email.signature", { accountId: "work", tab: "general" })).toBeNull();
    expect(resolveJaitDestination("jobs.job", { jobId: ".." })).toBeNull();
    const href = jaitDestinationHref("email.signature", { accountId: "work" });
    expect(matchJaitDestination("email.signature", new URL(`${href}&accountId=other`, "https://jait.test"))).toBeNull();
    expect(matchJaitDestination("email.signature", new URL("/settings?tab=email&accountId=work", "https://jait.test"))).toBeNull();
  });
});
