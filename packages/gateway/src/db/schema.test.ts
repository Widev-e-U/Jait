import { getTableConfig } from "drizzle-orm/sqlite-core";
import { expect, it } from "vitest";
import * as schema from "./schema.js";

it("declares unique SQLite index names and valid keys across all gateway tables", () => {
  const names = new Set<string>();
  for (const table of Object.values(schema)) {
    const { indexes, primaryKeys, foreignKeys, columns } = getTableConfig(table);
    for (const key of foreignKeys) {
      const reference = key.reference();
      expect(reference.columns.length).toBeGreaterThan(0);
      expect(reference.foreignColumns).toHaveLength(reference.columns.length);
      expect(columns).toEqual(expect.arrayContaining(reference.columns));
      expect(getTableConfig(reference.foreignTable).columns).toEqual(expect.arrayContaining(reference.foreignColumns));
    }
    for (const { config } of indexes) {
      expect(names.has(config.name), config.name).toBe(false);
      names.add(config.name);
      expect(config.columns.length).toBeGreaterThan(0);
    }
    for (const key of primaryKeys) {
      expect(columns).toEqual(expect.arrayContaining(key.columns));
    }
  }
  expect(names).toContain("idx_team_message_key");
});
