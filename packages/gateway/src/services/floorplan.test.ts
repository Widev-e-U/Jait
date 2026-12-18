import { mkdtemp, mkdir, rm, writeFile } from "node:fs/promises";
import { tmpdir } from "node:os";
import { join } from "node:path";
import { afterEach, describe, expect, it } from "vitest";
import { FloorplanService } from "./floorplan.js";

describe("FloorplanService.pageHtml", () => {
  const roots: string[] = [];

  afterEach(async () => {
    await Promise.all(roots.splice(0).map((root) => rm(root, { recursive: true, force: true })));
  });

  async function projectWithMap(): Promise<string> {
    const root = await mkdtemp(join(tmpdir(), "jait-floorplan-"));
    roots.push(root);
    await mkdir(join(root, "floorplan"), { recursive: true });
    await writeFile(
      join(root, "floorplan", "index.html"),
      "<!doctype html><html><head><title>Map</title></head><body></body></html>",
      "utf8",
    );
    return root;
  }

  it("is null until a map is built", async () => {
    const root = await mkdtemp(join(tmpdir(), "jait-floorplan-"));
    roots.push(root);
    await expect(new FloorplanService().pageHtml(root, { apiBase: "/api/floorplan" })).resolves.toBeNull();
  });

  it("inlines the Jait embed theme and names Jait as the ask engine", async () => {
    const root = await projectWithMap();
    const html = await new FloorplanService().pageHtml(root, {
      apiBase: "/api/floorplan",
      token: "tok",
      theme: "dark",
    });

    expect(html).toContain('<style id="jait-floorplan-embed">');
    expect(html).toContain('html.jait-embed[data-jait-theme="dark"]');
    expect(html).toContain("html.jait-embed #ask { display: none; }");
    expect(html).toContain("html.jait-embed #stage { background-image: none; }");
    expect(html).toContain('classList.add("jait-embed")');
    expect(html).toContain('var embedTheme = "dark";');
    expect(html).toContain('engine: "jait"');
    // The embed block lands in <head>, ahead of the viewer's own styles.
    expect(html!.indexOf("jait-floorplan-embed")).toBeLessThan(html!.indexOf("</head>"));
  });

  it("defaults the embed theme to the viewer fallback when Jait sends none", async () => {
    const root = await projectWithMap();
    const html = await new FloorplanService().pageHtml(root, { apiBase: "/api/floorplan" });
    expect(html).toContain('var embedTheme = "";');
  });
});
