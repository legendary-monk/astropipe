// End-to-end test of the built app on an emulated phone.
// Usage: node e2e/run.mjs PHOTO_FOLDER REFERENCE.fits [SCREENSHOT_FOLDER]
// REFERENCE.fits is the stack that the command-line tool makes from the same photos.
import assert from "node:assert/strict";
import { mkdtempSync, readFileSync, readdirSync } from "node:fs";
import { tmpdir } from "node:os";
import { join } from "node:path";
import { chromium, devices } from "playwright";
import { preview } from "vite";

const [folder, reference, shots] = process.argv.slice(2);
const names = readdirSync(folder).sort();
const photos = names.map((n) => join(folder, n));
const raw = names.filter((n) => n.endsWith(".dng"));

const server = await preview({ preview: { port: 4173 } });
const address = "http://localhost:4173/?checkpoint=0.2";
const profile = mkdtempSync(join(tmpdir(), "astro-e2e-"));
const context = await chromium.launchPersistentContext(profile, { ...devices["Pixel 7"], acceptDownloads: true });

const errors = [];
async function visit() {
  const page = await context.newPage();
  page.on("pageerror", (e) => errors.push(String(e)));
  page.on("console", (m) => m.type() === "error" && errors.push(m.text()));
  await page.goto(address);
  await page.locator("#home").waitFor();
  return page;
}
const shot = (page, name) => shots && page.screenshot({ path: join(shots, `${name}.png`) });
const visible = (page, text) => page.getByText(text).first().waitFor({ timeout: 90_000 });

/** Header values and pixels of a FITS file. */
function fits(bytes) {
  const header = {};
  let at = 0;
  for (;;) {
    const card = bytes.toString("latin1", at, at + 80);
    at += 80;
    if (card.startsWith("END")) break;
    header[card.slice(0, 8).trim()] = card.slice(10).trim();
  }
  at = Math.ceil(at / 2880) * 2880;
  const n = header.NAXIS1 * header.NAXIS2 * 3;
  return { header, data: Float32Array.from({ length: n }, (_, i) => bytes.readFloatBE(at + i * 4)) };
}

try {
  let page = await visit();
  await shot(page, "home");

  // Finished pictures are refused with an explanation.
  await page.setInputFiles("#files", photos.filter((p) => p.endsWith(".jpg")));
  await visible(page, "These are finished pictures");

  // Stop returns to the start without an error message.
  await page.setInputFiles("#files", photos);
  await page.locator("#stop").click();
  await page.locator("#home").waitFor();
  assert(!(await page.locator("#problem").isVisible()));

  // The browser ends the page in the middle of stacking.
  await page.setInputFiles("#files", photos);
  await visible(page, "Stacking");
  await page.waitForFunction(() => parseInt(document.querySelector("#count").textContent) > 50);
  await shot(page, "work");
  await page.close({ runBeforeUnload: false });

  page = await visit();
  await visible(page, "Unfinished session");
  await shot(page, "unfinished");
  const complete = Number((await page.locator("#unfinished-text").textContent()).match(/(\d+)%/)[1]);
  assert(complete > 0, "the checkpoint must hold part of the work");
  await page.setInputFiles("#again", photos.slice(0, 20));
  await visible(page, "not in the selection");
  await page.setInputFiles("#again", photos);
  await page.locator("#result").waitFor({ timeout: 120_000 });
  await visible(page, `Made from ${raw.length - 1} of ${raw.length} photos`);
  await page.waitForFunction(() => document.querySelector("#busy").textContent === "" && document.querySelector("#before").src);
  console.log(`resumed at ${complete}% of stacking`);
  await shot(page, "result");
  assert.match(await page.locator("#result-rejects").textContent(), /broken\.dng: Not a readable RAW photo/);

  // A slider changes the picture, and reset restores it.
  const pixels = () => page.evaluate(async () => {
    const c = document.querySelector("#view");
    const hash = await crypto.subtle.digest("SHA-256", c.getContext("2d").getImageData(0, 0, c.width, c.height).data);
    return [...new Uint8Array(hash)].join();
  });
  const idle = () => page.waitForFunction(() => document.querySelector("#busy").textContent === "");
  const automatic = await pixels();
  await page.locator("#stretch").fill("0.9");
  await idle();
  assert.notEqual(await pixels(), automatic);
  await page.getByText("Reset to automatic").click();
  await idle();
  assert.equal(await pixels(), automatic);

  // Comparison with one photo while the button is held.
  await page.locator("#compare").focus();
  await page.keyboard.down("Space");
  assert(await page.locator("#before").isVisible());
  await shot(page, "compare");
  await page.keyboard.up("Space");
  assert(!(await page.locator("#before").isVisible()));

  // Files.
  const save = async (kind) => {
    const [download] = await Promise.all([page.waitForEvent("download"), page.locator(`[data-kind=${kind}]`).click()]);
    return readFileSync(await download.path());
  };
  const jpeg = await save("jpeg");
  assert.equal(jpeg.readUInt16BE(0), 0xffd8);
  await page.getByText("Files for other editors").click();
  const tiff = await save("tiff");
  const web = fits(await save("fits")), cli = fits(readFileSync(reference));
  assert.deepEqual(web.header, cli.header);
  assert(tiff.length > web.header.NAXIS1 * web.header.NAXIS2 * 6);

  // Frames enter in another order and in a resumed run, so only rounding may differ.
  const sorted = Float32Array.from(web.data, (v, i) => Math.abs(v - cli.data[i])).sort();
  const spread = Float32Array.from(cli.data).sort();
  const noise = (spread[(spread.length * 0.5) | 0] - spread[(spread.length * 0.16) | 0]);
  const [typical, high] = [0.5, 0.999].map((q) => sorted[(sorted.length * q) | 0] / noise);
  console.log(`difference from the command line: median ${typical.toExponential(1)}, 99.9% ${high.toExponential(1)} of the noise`);
  assert(typical < 0.001 && high < 0.5);

  // The installed app opens the last picture without a network.
  await page.evaluate(() => navigator.serviceWorker.ready);
  await page.close();
  await context.setOffline(true);
  await server.close();
  page = await visit();
  await page.getByText("Open last picture").click();
  await visible(page, "Made from");
  await page.getByText("Technical report").click();
  console.log(await page.locator("#report").textContent());
  await shot(page, "report");
  assert.deepEqual(errors, []);
  console.log("passed");
} finally {
  await context.close();
  await server.close().catch(() => {});
}
