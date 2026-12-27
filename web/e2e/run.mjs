// End-to-end test of the built app on an emulated phone.
// Usage: node e2e/run.mjs PHOTO_FOLDER REFERENCE.fits [SCREENSHOT_FOLDER]
// REFERENCE.fits is the stack that the command-line tool makes from the same photos.
// The environment variable LANDSCAPE can name a folder with photos that show a landscape, and DARKS a
// folder with dark photos for them.
import assert from "node:assert/strict";
import { mkdtempSync, readFileSync, readdirSync, writeFileSync } from "node:fs";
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

  // One photo is not a session.
  await page.setInputFiles("#files", photos.filter((p) => p.endsWith(".jpg")));
  await visible(page, "Select at least 3 photos");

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
  await page.waitForFunction(() => document.querySelector("#busy").textContent === "" && document.querySelector("#view").width > 300);
  console.log(`resumed at ${complete}% of stacking`);
  await shot(page, "result");
  assert.match(await page.locator("#result-rejects").textContent(), /broken\.dng: Not a readable photo/);

  // A slider changes the picture, and reset restores it.
  const pixels = () => page.evaluate(async () => {
    const c = document.querySelector("#view");
    const hash = await crypto.subtle.digest("SHA-256", c.getContext("2d").getImageData(0, 0, c.width, c.height).data);
    return [...new Uint8Array(hash)].join();
  });
  const idle = () => page.waitForFunction(() => document.querySelector("#busy").textContent === "");
  const automatic = await pixels();
  await page.getByRole("tab", { name: "Light" }).click();
  await page.locator("#stretch").fill("0.9");
  await idle();
  const lifted = await pixels();
  assert.notEqual(lifted, automatic);
  await shot(page, "light");
  await page.getByRole("button", { name: "Undo" }).click();
  await idle();
  assert.equal(await pixels(), automatic);
  await page.getByRole("button", { name: "Redo" }).click();
  await idle();
  assert.equal(await pixels(), lifted);
  await page.getByText("Reset to automatic").click();
  await idle();
  assert.equal(await pixels(), automatic);

  // Histogram: a dragged black point darkens the picture, one colour changes alone, undo returns.
  const average = () => page.evaluate(() => {
    const c = document.querySelector("#view");
    const d = c.getContext("2d").getImageData(0, 0, c.width, c.height).data;
    const sum = [0, 0, 0];
    d.forEach((v, i) => i % 4 < 3 && (sum[i % 4] += v));
    return sum.map((v) => (v * 4) / d.length);
  });
  await page.getByText("Reset to automatic").click();
  await idle();
  const plain = await average();
  await page.getByRole("tab", { name: "Histogram" }).click();
  await page.getByRole("button", { name: "Zoom shadows" }).click();
  await page.evaluate(() => scrollTo(0, 0));
  const point = await page.locator(".point").first().boundingBox();
  const [px, py] = [point.x + point.width / 2, point.y + 12];
  await page.mouse.move(px, py);
  await page.mouse.down();
  await page.mouse.move(px + 80, py, { steps: 4 });
  await page.mouse.up();
  await idle();
  await shot(page, "histogram");
  assert(Number(await page.locator("#level-0").inputValue()) > 0.03);
  const dark = await average();
  assert(dark.every((v, c) => v < plain[c] - 3), `${plain} to ${dark}`);
  await page.evaluate(() => scrollTo(0, 0));
  await page.getByRole("button", { name: "Undo" }).click();
  await page.getByRole("button", { name: "Red", exact: true }).click();
  await page.locator("#level-1").fill("0.3");
  await page.locator("#level-1").blur();
  await idle();
  const red = await average();
  assert(red[0] > plain[0] + 5 && Math.abs(red[1] - plain[1]) < 0.1 && Math.abs(red[2] - plain[2]) < 0.1, `${plain} to ${red}`);
  await shot(page, "histogram-red");
  await page.getByText("Reset to automatic").click();
  await idle();

  // Crop with a handle. The full picture returns while the crop tool is open.
  const size = () => page.evaluate(() => [document.querySelector("#view").width, document.querySelector("#view").height]);
  const full = await size();
  await page.getByRole("tab", { name: "Crop" }).click();
  const corner = await page.locator('[data-corner="lt"]').boundingBox();
  await page.mouse.move(corner.x + corner.width / 2, corner.y + corner.height / 2);
  await page.mouse.down();
  await page.mouse.move(corner.x + 90, corner.y + 90, { steps: 4 });
  await page.mouse.up();
  await shot(page, "crop");
  await page.getByRole("tab", { name: "Sky" }).click();
  await idle();
  const cropped = await size();
  assert(cropped[0] < full[0] * 0.95 && cropped[1] < full[1] * 0.95, `crop ${full} to ${cropped}`);
  await shot(page, "sky");
  await page.getByText("Reset to automatic").click();
  await idle();
  assert.deepEqual(await size(), full);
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

  await page.getByText("Technical report").click();
  assert.match(await page.locator("#report").textContent(), /"camera"/);

  // The same photos become star trails without another measurement.
  await page.getByText("Stack again in another way").click();
  await page.locator("#restack").getByText("Star trails", { exact: true }).first().click();
  await page.locator("#restack").getByText("Expert options").click();
  await shot(page, "again");
  await page.locator("#restack-now").click();
  await visible(page, "Star trails. Made from");
  await idle();
  await shot(page, "trails");

  // The files open again as pictures: a JPEG, a 16-bit TIFF, the FITS stack and one RAW photo.
  const outputs = mkdtempSync(join(tmpdir(), "astro-files-"));
  const fitsFile = await save("fits");
  for (const [name, bytes] of [["a.jpg", jpeg], ["b.tif", tiff], ["c.fits", fitsFile], ["d.dng", readFileSync(photos.find((p) => p.endsWith(".dng") && !p.endsWith("broken.dng")))]]) {
    writeFileSync(join(outputs, name), bytes);
    await page.getByText("Open another picture").click();
    await page.setInputFiles("#picture", join(outputs, name));
    await visible(page, `${name}, `);
    await idle();
    await shot(page, `open-${name}`);
  }
  await page.getByRole("button", { name: "Nebula" }).click();
  await idle();
  assert.equal((await save("jpeg")).readUInt16BE(0), 0xffd8);
  await page.getByText("Open another picture").click();
  await page.setInputFiles("#picture", photos.find((p) => p.endsWith("broken.dng")));
  await visible(page, "This file could not be opened");

  // A landscape is found without a question. The user can then correct its border.
  if (process.env.LANDSCAPE) {
    const list = readdirSync(process.env.LANDSCAPE).sort().map((n) => join(process.env.LANDSCAPE, n));
    if (process.env.DARKS) {
      const darks = readdirSync(process.env.DARKS).map((n) => join(process.env.DARKS, n));
      await page.locator("#stacking").getByText("Expert options").click();
      await page.setInputFiles("#first-dark", darks);
      await visible(page, `Dark photos: ${darks.length}`);
      await shot(page, "expert");
    }
    await page.setInputFiles("#files", list);
    await visible(page, `Sky and landscape. Made from ${list.length} of ${list.length}`);
    await idle();
    await shot(page, "landscape");
    assert.ok(!(await page.locator("#note").isVisible()), "the dark photos fit");
    const found = await pixels();
    await page.getByRole("tab", { name: "Landscape" }).click();
    await page.locator("#land").fill("1");
    await idle();
    assert.notEqual(await pixels(), found);
    await page.getByRole("button", { name: "Paint landscape" }).click();
    await page.evaluate(() => scrollTo(0, 0));
    const box = await page.locator("#border").boundingBox();
    await page.mouse.move(box.x + box.width * 0.3, box.y + box.height * 0.2);
    await page.mouse.down();
    await page.mouse.move(box.x + box.width * 0.5, box.y + box.height * 0.2, { steps: 5 });
    await page.mouse.up();
    await shot(page, "border");
    await page.locator("#repaint").click();
    await page.locator("#work").waitFor();
    await visible(page, "Sky and landscape. Made from");
    await idle();
    await shot(page, "border-after");
    await page.getByText("Open another picture").click();
    await page.setInputFiles("#picture", join(outputs, "d.dng"));
    await visible(page, "d.dng, ");
  }

  // The installed app opens the last picture without a network.
  await page.evaluate(() => navigator.serviceWorker.ready);
  await page.close();
  await context.setOffline(true);
  await server.close();
  page = await visit();
  await page.getByText("Continue with last picture").click();
  await visible(page, "d.dng, ");
  assert.deepEqual(errors, []);
  console.log("passed");
} finally {
  await context.close();
  await server.close().catch(() => {});
}
