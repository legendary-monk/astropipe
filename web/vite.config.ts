import { createHash } from "node:crypto";
import { readdirSync } from "node:fs";
import { defineConfig } from "vite";
import type { Plugin } from "vite";

/** Saves all files of a version on the phone, so the installed app starts without a network. */
function offline(): Plugin {
  return {
    name: "offline",
    apply: "build",
    generateBundle(_, bundle) {
      const files = ["/", ...Object.keys(bundle).filter((f) => f !== "index.html").map((f) => `/${f}`), ...readdirSync("public").map((f) => `/${f}`)];
      const contents = Object.values(bundle).map((f) => (f.type === "chunk" ? f.code : f.source));
      const hash = createHash("sha256");
      contents.forEach((c) => hash.update(c));
      this.emitFile({
        type: "asset",
        fileName: "sw.js",
        source: `const NAME = "app-${hash.digest("hex").slice(0, 12)}", FILES = ${JSON.stringify(files)};
addEventListener("install", (e) => e.waitUntil(caches.open(NAME).then((c) => c.addAll(FILES))));
addEventListener("activate", (e) => e.waitUntil(caches.keys().then((all) => Promise.all(all.filter((k) => k !== NAME).map((k) => caches.delete(k))))));
addEventListener("fetch", (e) => {
  if (e.request.method === "GET" && new URL(e.request.url).origin === location.origin)
    e.respondWith(caches.open(NAME).then((c) => c.match(e.request, { ignoreSearch: true, ignoreVary: true })).then((hit) => hit ?? fetch(e.request)));
});
`,
      });
    },
  };
}

export default defineConfig({ worker: { format: "es" }, build: { target: "es2022" }, plugins: [offline()] });
