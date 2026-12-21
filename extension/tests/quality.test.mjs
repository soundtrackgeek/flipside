import { test } from "node:test";
import assert from "node:assert/strict";
import { readFileSync } from "node:fs";
import { runInNewContext } from "node:vm";
import { parseHTML } from "linkedom";

const source = readFileSync(new URL("../content.js", import.meta.url), "utf8");
for (const [status, expected] of [["aac", "AAC"], ["lossless", "FLAC ✓"], ["unknown", "Catalog"]]) {
  test("Tidal catalog and verification: " + status, async () => {
    const { document } = parseHTML("<html><body></body></html>");
    const window = { FlipsideSites: { extract: () => ({ artist: "Girls Aloud", album: "Out Of Control", year: 2008 }) } };
    window.top = window;
    const messages = [];
    const chrome = { storage: { local: { get: async () => ({}) } }, runtime: {
      async sendMessage(msg) {
        messages.push(msg);
        if (msg.type === "check") return { ok: true, data: { deezer: { state: "found", id: "t-123" } } };
        if (msg.type === "verifyTidal") return status === "unknown" ? { ok: false, error: "Timeout" } : { ok: true, data: { status, detail: "Result" } };
        return { ok: true, data: {} };
      }
    }};
    runInNewContext(source, { window, document, chrome, URL, location: { href: "https://example.org/" },
      setInterval: fn => fn(), setTimeout: fn => fn(), clearTimeout() {} });
    await new Promise(resolve => setImmediate(resolve));
    const wrap = document.getElementById("flipside-connector-host").shadowRoot.querySelector(".wrap");
    const click = action => wrap.onclick({ target: wrap.querySelector('[data-act="' + action + '"]') });
    assert.match(wrap.textContent, /Tidal Catalog/);
    await click("toggle");
    assert.equal(messages[0].year, 2008);
    assert.equal(wrap.querySelector('[data-f="year"]').value, "2008");
    await click("verify");
    assert.equal(messages.at(-1).tidalId, "t-123");
    assert.ok(wrap.querySelector(".pill").textContent.includes("Tidal " + expected));
    assert.ok(!messages.some(m => m.type === "get"));
  });
}
