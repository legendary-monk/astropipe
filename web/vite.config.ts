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
// The page comes from the network when there is one, so a new version shows at once. All other
// files have unique names. The cache of the version before stays, because an open page may need it.
addEventListener("install", (e) => { skipWaiting(); e.waitUntil(caches.open(NAME).then((c) => c.addAll(FILES))); });
addEventListener("activate", (e) => e.waitUntil(caches.keys().then((all) => Promise.all(all.filter((k) => k !== NAME).slice(0, -1).map((k) => caches.delete(k)))).then(() => clients.claim())));
const saved = (r) => caches.open(NAME).then((c) => c.match(r, { ignoreSearch: true, ignoreVary: true })).then((hit) => hit ?? caches.match(r, { ignoreSearch: true, ignoreVary: true }));
const page = async (r) => {
  const hit = await saved(r);
  try {
    const fresh = await fetch(r, { cache: "no-cache", signal: hit ? AbortSignal.timeout(4000) : undefined });
    return fresh.ok || !hit ? fresh : hit;
  } catch (e) {
    if (hit) return hit;
    throw e;
  }
};
addEventListener("fetch", (e) => {
  if (e.request.method !== "GET" || new URL(e.request.url).origin !== location.origin) return;
  e.respondWith(e.request.mode === "navigate" ? page(e.request.url) : saved(e.request).then((hit) => hit ?? fetch(e.request)));
});
`,
      });
    },
  };
}

export default defineConfig({ worker: { format: "es" }, build: { target: "es2022" }, plugins: [offline()] });
