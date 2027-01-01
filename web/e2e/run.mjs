// End-to-end test of the built app: stacking on an emulated phone, editing also on a tablet and a
// computer.
// Usage: node e2e/run.mjs PHOTO_FOLDER REFERENCE.fits [SCREENSHOT_FOLDER]
// REFERENCE.fits is the stack that the command-line tool makes from the same photos.
// The environment variable LANDSCAPE can name a folder with photos that show a landscape, and DARKS a
// folder with dark photos for them. ORION can name the picture that `cargo run --example orion` draws.
import assert from "node:assert/strict";
import { mkdtempSync, readFileSync, readdirSync, writeFileSync } from "node:fs";
import { tmpdir } from "node:os";
import { basename, join } from "node:path";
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

const browser = await chromium.launch();

const errors = [];
async function visit() {
  const page = await context.newPage();
  page.on("pageerror", (e) => errors.push(String(e)));
  page.on("console", (m) => m.type() === "error" && errors.push(m.text()));
  await page.goto(address);
  await page.locator("#landing").waitFor();
  return page;
}
const shot = (page, name) => shots && page.screenshot({ path: join(shots, `${name}.png`) });
const visible = (page, text) => page.getByText(text).first().waitFor({ timeout: 90_000 });

/** Opens a picture from the start page or from the editor. */
async function open(page, file) {
  if (await page.locator("#app").count()) {
    await page.getByRole("button", { name: "File", exact: true }).click();
    await page.getByRole("button", { name: "Start page" }).click();
  }
  await page.setInputFiles("#picture", file);
  await page.locator("#name").getByText(basename(file)).waitFor({ timeout: 90_000 });
  await editor(page).idle();
}

/** Waits for the page after a stack and goes on to the editor. */
async function finished(page) {
  await page.locator("#done").waitFor({ timeout: 120_000 });
  const seen = await page.evaluate(() => {
    const light = (id) => {
      const c = document.querySelector(id), d = c.getContext("2d").getImageData(0, 0, c.width, c.height).data;
      return d.reduce((s, v, i) => s + (i % 4 < 3 ? v : 0), 0) / d.length;
    };
    return { stacked: light("#stacked"), one: light("#one-photo"), wide: document.documentElement.scrollWidth <= innerWidth };
  });
  assert(seen.stacked > 5 && seen.one > 1 && seen.wide, JSON.stringify(seen));
  await shot(page, "done");
}
const onward = async (page) => {
  await page.getByRole("button", { name: "Continue in the editor" }).click();
  await page.locator("#result").waitFor();
};

/** The start page: a line to drag, two ways, and the back button of the browser. */
async function start(page) {
  const line = page.getByRole("slider", { name: "Steps from one photo" }), read = page.locator("#line-read");
  await read.getByText("128 photos").waitFor();
  // The picture is on the screen, brighter on the side of the editor.
  await page.waitForFunction(() => document.querySelector("#orion").width > 300);
  const look = () => page.locator("#landing").screenshot().then((b) => b.toString("base64"));
  const before = await look();
  await line.focus();
  await page.keyboard.press("End");
  await read.getByText("Finished").waitFor();
  assert.notEqual(await look(), before);
  await page.keyboard.press("Home");
  await read.getByText("Dark and noisy").waitFor();
  const b = await line.boundingBox();
  await page.mouse.move(b.x + 5, b.y + 30);
  await page.mouse.down();
  await page.mouse.move(b.x + b.width * 0.8, b.y + 30, { steps: 4 });
  await page.mouse.up();
  await read.getByText("Colour").waitFor();
  assert(await page.evaluate(() => document.documentElement.scrollWidth <= innerWidth));
  await page.getByRole("button", { name: "Stack photos" }).click();
  await page.locator("#home").waitFor();
  await page.goBack();
  await page.locator("#landing").waitFor();
  await page.setInputFiles("#picture", { name: "phone.heic", mimeType: "image/heic", buffer: Buffer.from("no") });
  await visible(page, "The app cannot read phone.heic");
  await page.getByRole("button", { name: "Stack photos" }).click();
  await page.locator("#home").waitFor();
}

/** What the tests need from the editor. */
const editor = (page) => {
  const idle = () => page.waitForFunction(() => document.querySelector("#busy")?.textContent === "" && document.querySelector("#view").width > 300);
  /** Result of a function that gets the pixels of the shown picture. */
  const read = async (f, ...more) => {
    await idle();
    return page.evaluate(([body, more]) => {
      const c = document.querySelector("#view");
      return new Function("d", "w", "h", "more", `return (${body})(d, w, h, ...more)`)(c.getContext("2d").getImageData(0, 0, c.width, c.height).data, c.width, c.height, more);
    }, [f.toString(), more]);
  };
  return {
    idle,
    read,
    tap: (name) => page.getByRole("button", { name, exact: true }).locator("visible=true").first().click(),
    /** Undo or redo. The button also names the change. */
    go: (word) => page.getByRole("button", { name: new RegExp(`^${word}( |$)`) }).locator("visible=true").first().click(),
    show: (panel) => page.locator(`[data-panel=${panel}]`).click(),
    pixels: () => read(async (d) => [...new Uint8Array(await crypto.subtle.digest("SHA-256", d))].join()),
    size: () => read((_, w, h) => [w, h]),
    /** Average red, green and blue. */
    average: () => read((d) => {
      const sum = [0, 0, 0];
      d.forEach((v, i) => i % 4 < 3 && (sum[i % 4] += v));
      return sum.map((v) => (v * 4) / d.length);
    }),
    /** Average brightness around a position from 0 to 1. */
    at: (x, y) => read((d, w, h, x, y) => {
      let sum = 0;
      for (let j = -5; j < 5; j++) for (let i = -5; i < 5; i++) for (let c = 0; c < 3; c++) sum += d[((Math.round(h * y) + j) * w + Math.round(w * x) + i) * 4 + c];
      return sum / 300;
    }, x, y),
    /** Red minus green around a position in the window. */
    async tint(x, y) {
      const b = await page.locator("#view").boundingBox();
      return read((d, w, h, x, y) => {
        let sum = 0;
        for (let j = -5; j < 5; j++) for (let i = -5; i < 5; i++) {
          const at = ((Math.round(h * y) + j) * w + Math.round(w * x) + i) * 4;
          sum += d[at] - d[at + 1];
        }
        return sum / 100;
      }, (x - b.x) / b.width, (y - b.y) / b.height);
    },
    /** Drags from one position to others, as shares of an element. */
    async drag(target, ...path) {
      const b = await target.boundingBox();
      const [first, ...rest] = path.map(([x, y]) => [b.x + b.width * x, b.y + b.height * y]);
      await page.mouse.move(...first);
      await page.mouse.down();
      for (const p of rest) await page.mouse.move(...p, { steps: 5 });
      await page.mouse.up();
    },
    passes: () => page.locator("#passes b").allTextContents(),
    layers: () => page.locator(".ly .nm b").allTextContents(),
    /** The page never scrolls, and no fixed control lies outside the window or loses its text. */
    async fits() {
      const bad = await page.evaluate(() => {
        const out = document.documentElement.scrollHeight > innerHeight || document.documentElement.scrollWidth > innerWidth ? ["page"] : [];
        for (const b of document.querySelectorAll("#top button, #tools button, #rail button, .ft button, #opts button")) {
          const r = b.getBoundingClientRect(), t = b.querySelector(".t");
          if (!r.width) continue;
          if (r.left < 0 || r.top < 0 || r.right > innerWidth + 1 || r.bottom > innerHeight + 1 || (t && t.scrollWidth > t.clientWidth + 1)) out.push(b.textContent || b.ariaLabel);
        }
        return out;
      });
      assert.deepEqual(bad, [], `at ${JSON.stringify(page.viewportSize())}`);
    },
  };
};

async function window(options, url = address) {
  const other = await browser.newContext(options);
  const page = await other.newPage();
  page.on("pageerror", (e) => errors.push(String(e)));
  page.on("console", (m) => m.type() === "error" && errors.push(m.text()));
  await page.goto(url);
  return page;
}

/** Finds a landscape without a question, on a computer. The user then corrects the horizon. */
async function landscape(folder, darks) {
  // Without a checkpoint, so a stop has nothing to continue from.
  const page = await window({ viewport: { width: 1440, height: 900 } }, address.replace("0.2", "999"));
  const e = editor(page);
  const list = (dir) => readdirSync(dir).sort().map((n) => join(dir, n));
  const done = async () => {
    // The page after a stack comes only the first time. Another stack returns to the editor.
    await page.locator("#done, #result").locator("visible=true").waitFor({ timeout: 120_000 });
    if (await page.locator("#done").isVisible()) await onward(page);
    await e.idle();
    assert.match(await page.locator("#facts").textContent(), /^Sky and landscape\. /);
    assert.equal(await page.locator("#note").getAttribute("hidden"), "", "the dark photos fit");
  };
  // The header of a FITS file tells that a photo is a dark one.
  const cards = ["SIMPLE  =                    T", "IMAGETYP= 'Dark Frame'", "END"].map((c) => c.padEnd(80)).join("");
  await page.setInputFiles("#files", { name: "one.fits", mimeType: "image/fits", buffer: Buffer.from(cards) });
  await visible(page, "The app added 1 dark. Now choose the photos of the sky.");
  await page.getByRole("button", { name: "Remove darks" }).click();
  if (darks) {
    await page.setInputFiles("#first-dark", list(darks));
    await visible(page, `Darks: ${list(darks).length}`);
  }
  await shot(page, "stacking");
  await page.setInputFiles("#files", list(folder));
  // A second tab waits, because it would delete the files of the first one.
  await visible(page, "Finding the stars");
  const second = await page.context().newPage();
  await second.goto(address);
  await visible(second, "open in another tab");
  assert(await second.locator("#files").isDisabled());
  await second.close();
  await done();
  await page.getByRole("button", { name: "Automatic The app" }).click();
  const [ground, sky] = [await e.at(0.5, 0.95), await e.at(0.5, 0.1)];
  await page.locator("#land").fill("1");
  assert((await e.at(0.5, 0.95)) > ground + 5);
  assert.equal(await e.at(0.5, 0.1), sky);
  await shot(page, "landscape");

  await e.show("stack");
  await e.fits();
  await e.tap("Paint landscape");
  await e.fits();
  await e.drag(page.locator("#border"), [0.3, 0.2], [0.5, 0.2]);
  await shot(page, "horizon");
  await e.tap("Done");
  await page.getByRole("region", { name: "Stacking" }).getByText("Exact settings").focus();
  await page.keyboard.press("Enter");
  await page.locator("#again-rejection").selectOption("exact");
  await page.locator("#again-high").fill("4");
  // A stop in the second pass. The stack starts again from the measurement, and the edits stay.
  await page.locator("#restack").click();
  await visible(page, "Removing satellites");
  await page.locator("#stop").click();
  await page.locator("#home").waitFor();
  await page.setInputFiles("#again", list(folder));
  await done();
  await e.show("base");
  assert.equal(await page.locator("#land").inputValue(), "1");
  assert.notEqual(await e.at(0.4, 0.2), sky);
  await shot(page, "horizon-after");
  await e.show("stack");
  assert.equal(await page.locator("#again-high").inputValue(), "4");

  // The user marks a comet in the first and the last photo, with a loupe for the exact place.
  await page.locator("#comet").click();
  const comet = page.getByRole("dialog", { name: "Mark the comet" }), follow = comet.getByRole("button", { name: "Follow the comet" });
  await comet.getByText(/^frame0023\.dng, /).waitFor({ timeout: 60_000 });
  assert(await follow.isDisabled());
  for (const side of await comet.locator(".glass > canvas:first-child").all()) await e.drag(side, [0.4, 0.3], [0.5, 0.3]);
  assert.equal(await comet.locator(".loupe:visible").count(), 2);
  await shot(page, "comet");
  await follow.click();
  await visible(page, "The comet stays sharp");

  // One more stack with everything: the comet, half the size, and other dark photos, which need a new measurement.
  await page.getByRole("region", { name: "Stacking" }).getByText("Exact settings").click();
  await page.locator("#again-size").selectOption({ label: "Half size, less grain" });
  if (darks) {
    await visible(page, `uses the ${list(darks).length} darks of the last one again`);
    await page.setInputFiles("#again-dark", list(darks).slice(0, 5));
    await visible(page, `does not use the ${list(darks).length} darks of the last one`);
  }
  await page.locator("#restack").click();
  await visible(page, darks ? "Finding the stars" : "Lining up the photos");
  await done();
  const [wide] = JSON.parse(await page.locator("#report").textContent()).size;
  assert(wide > 400 && wide <= 512, `${wide} pixels`);
  await e.show("stack");
  if (darks) await visible(page, "Darks: 5");
  assert((await e.at(0.5, 0.1)) !== (await e.at(0.5, 0.95)));
  await shot(page, "comet-after");

  // The made-up stars of the test photos are on no map.
  await page.locator("#map").click();
  await page.locator("#map-on").click();
  await visible(page, "No star map: ");
  await page.keyboard.press("Escape");

  // Aligned photos come as one ZIP file when the browser cannot open folders.
  await page.evaluate(() => delete Window.prototype.showDirectoryPicker && delete window.showDirectoryPicker);
  const [zip] = await Promise.all([page.waitForEvent("download", { timeout: 90_000 }), page.locator("#aligned").click()]);
  const bytes = readFileSync(await zip.path());
  assert.equal(bytes.readUInt32LE(0), 0x04034b50);
  assert.equal(bytes.readUInt16LE(bytes.length - 12), list(folder).length);
  await visible(page, `${list(folder).length} aligned photos saved`);
  await page.context().close();
}

/** The tools of the left bar on a tablet: straighten, paint an area, and pick a colour to change it. */
async function leftBar(file) {
  const page = await window({ viewport: { width: 1280, height: 854 }, hasTouch: true, isMobile: true });
  await open(page, file);
  const e = editor(page);
  await page.getByRole("button", { name: "Automatic The app" }).click();
  await page.getByRole("button", { name: "Pinch to zoom" }).click();
  await page.locator("section.pn .close").first().click();
  const start = await e.pixels(), full = await e.size();

  // A straight horizon has no black corners. Cancel leaves no trace, and Undo brings the frame back.
  const corners = () => e.read((d, w, h) => [[0, 0], [w - 4, 0], [0, h - 4], [w - 4, h - 4]].map(([x, y]) => {
    let sum = 0;
    for (let j = 0; j < 4; j++) for (let i = 0; i < 4; i++) sum += d[((y + j) * w + x + i) * 4 + 1];
    return sum;
  }));
  await e.tap("Crop");
  await page.locator("#straighten").fill("7.5");
  await e.tap("Cancel");
  assert.equal(await e.pixels(), start);
  await e.tap("Crop");
  await page.locator("#straighten").fill("7.5");
  await e.fits();
  await shot(page, "tablet-straighten");
  await e.tap("Apply");
  const level = await e.size();
  assert(level[0] < full[0] && Math.abs(level[0] / level[1] - full[0] / full[1]) < 0.01, `${full} to ${level}`);
  assert((await corners()).every((v) => v > 0), `${await corners()}`);
  await page.getByRole("button", { name: "Undo Crop" }).click();
  assert.equal(await e.pixels(), start);

  // The brush brings its own layer. Without paint it goes away again.
  await e.tap("Paint area");
  assert.deepEqual(await e.layers(), ["Painted area", "Base"]);
  await e.fits();
  await e.tap("Done");
  assert.deepEqual(await e.passes(), ["Automatic base"]);
  await e.tap("Paint area");
  await e.drag(page.locator("#sheet"), [0.3, 0.3], [0.7, 0.3]);
  await page.locator("#effect-warmth").fill("1");
  await shot(page, "tablet-paint-area");
  await e.tap("Done");
  assert.equal(await page.locator("#mask").isVisible(), false);
  assert.notEqual(await e.pixels(), start);
  await e.go("Undo");
  await e.go("Undo");
  await e.go("Undo");
  assert.equal(await e.pixels(), start);

  // One tap picks a colour, and one slider takes it away. Other places stay as they were.
  const strongest = () => e.read((d, w, h) => {
    let best = [0, 0, 0];
    for (let y = 40; y < h - 40; y += 8) for (let x = 40; x < w - 40; x += 8) {
      let [low, high] = [255, 0];
      for (const [i, j] of [[0, 0], [-6, 0], [6, 0], [0, -6], [0, 6]]) {
        const at = ((y + j) * w + x + i) * 4;
        low = Math.min(low, d[at] - d[at + 1]);
        high = Math.max(high, d[at], d[at + 1], d[at + 2]);
      }
      if (high < 240 && low > best[0]) best = [low, x / w, y / h];
    }
    return best;
  });
  const red = (x, y) => e.read((d, w, h, x, y) => {
    const at = (Math.round(y * h) * w + Math.round(x * w)) * 4;
    return Math.max(d[at], d[at + 1], d[at + 2]) - Math.min(d[at], d[at + 1], d[at + 2]);
  }, x, y);
  const touch = async (x, y) => {
    const b = await page.locator("#view").boundingBox();
    await page.touchscreen.tap(b.x + b.width * x, b.y + b.height * y);
  };
  const [force, x, y] = await strongest();
  assert(force > 15, `the picture has a red place: ${force}`);
  await e.tap("Pick colour");
  await touch(x, y);
  await page.locator("#effect-saturation").waitFor();
  assert.match(await page.locator(".swatch").textContent(), /^[A-Z][a-z ]+, hue \d+\u00b0R \d+ G \d+ B \d+$/);
  assert.equal(await e.pixels(), start, "the layer waits for a slider");
  const before = await red(x, y);
  await page.locator("#effect-saturation").fill("-1");
  assert((await red(x, y)) < 0.25 * before, `${before} to ${await red(x, y)}`);
  await e.fits();
  await shot(page, "tablet-picked");
  const reduced = await e.pixels();
  // Hue gives the place another colour, with the same strength.
  await page.locator("#effect-saturation").fill("0");
  await page.locator("#effect-hue").fill("120");
  const greener = (x, y) => e.read((d, w, h, x, y) => {
    const at = (Math.round(y * h) * w + Math.round(x * w)) * 4;
    return d[at + 1] - d[at];
  }, x, y);
  assert(await greener(x, y) > 5, `green after the turn: ${await greener(x, y)}`);
  await shot(page, "tablet-hue");
  await page.locator("#effect-hue").fill("0");
  await page.locator("#effect-saturation").fill("-1");
  assert.equal(await e.pixels(), reduced);
  await page.locator("#effect-show").check();
  assert.notEqual(await e.pixels(), reduced);
  await e.tap("Done");
  assert.equal(await e.pixels(), reduced, "the selection is only a view");
  // A tap that nobody uses leaves no layer.
  while (await page.getByRole("button", { name: /^Undo ./ }).isEnabled().catch(() => false)) await e.go("Undo");
  assert.equal(await e.pixels(), start);
  await e.tap("Pick colour");
  await touch(x, y);
  await page.locator("#effect-saturation").waitFor();
  await e.tap("Done");
  assert.deepEqual(await e.passes(), ["Automatic base"]);

  // The dim sky has too little colour. The app says so and offers what helps.
  const dull = await e.read((d, w, h) => {
    let best = [255, 0, 0];
    for (let y = 40; y < h - 40; y += 8) for (let x = 40; x < w - 40; x += 8) {
      let far = 0;
      for (let j = -6; j <= 6; j += 3) for (let i = -6; i <= 6; i += 3) {
        const p = d.slice(((y + j) * w + x + i) * 4, ((y + j) * w + x + i) * 4 + 3);
        far = Math.max(far, Math.max(...p) - Math.min(...p), Math.max(...p) > 200 ? 255 : 0);
      }
      if (far < best[0]) best = [far, x / w, y / h];
    }
    return best;
  });
  await e.tap("Pick colour");
  await touch(dull[1], dull[2]);
  await visible(page, "This spot is almost grey");
  await page.locator("#effect-warmth").fill("1");
  assert((await red(dull[1], dull[2])) > 5, `colour on grey: ${await red(dull[1], dull[2])}`);
  await e.fits();
  await e.tap("Make this area neutral");
  await e.idle();
  assert.deepEqual(await e.passes(), ["Automatic base", "1. Neutral area"]);
  await e.tap("Done");
  while (await page.getByRole("button", { name: /^Undo ./ }).isEnabled().catch(() => false)) await e.go("Undo");
  assert.equal(await e.pixels(), start);

  // An edit point changes only its circle. It can move and change its size, also with two fingers.
  const light = (x, y) => e.read((d, w, h, x, y) => {
    let sum = 0;
    for (let j = -4; j <= 4; j++) for (let i = -4; i <= 4; i++) sum += d[((Math.round(y * h) + j) * w + Math.round(x * w) + i) * 4 + 1];
    return sum / 81;
  }, x, y);
  const [mid, side, new_] = [await light(0.5, 0.5), await light(0.8, 0.5), await light(0.7, 0.6)];
  await e.tap("Edit point");
  await touch(0.5, 0.5);
  await page.locator("#circle-size").waitFor();
  await page.locator("#effect-brightness").fill("1");
  assert(await light(0.5, 0.5) > mid + 3, `${mid} to ${await light(0.5, 0.5)}`);
  assert.equal(await light(0.8, 0.5), side);
  await e.fits();
  await shot(page, "tablet-edit-point");
  const cdp = await page.context().newCDPSession(page);
  const fingers = (type, points) => cdp.send("Input.dispatchTouchEvent", { type, touchPoints: points.map(([x, y], id) => ({ x, y, id })) });
  const centre = async (what) => {
    const b = await page.locator(`#points ${what}`).boundingBox();
    return [b.x + b.width / 2, b.y + b.height / 2];
  };
  const wide = async () => (await page.locator("#points .circle").boundingBox()).width;
  const view = await page.locator("#view").boundingBox();
  const [px, py] = await centre(".pin.on");
  await fingers("touchStart", [[px, py]]);
  for (let i = 1; i <= 8; i++) await fingers("touchMove", [[px + (0.2 * view.width * i) / 8, py + (0.1 * view.height * i) / 8]]);
  await fingers("touchEnd", []);
  await page.waitForTimeout(300);
  await e.idle();
  assert.equal(await light(0.5, 0.5), mid);
  assert(await light(0.7, 0.6) > new_ + 3);
  const [size, zoomed] = [await wide(), await page.locator("#zoom").textContent()], [qx, qy] = await centre(".pin.on");
  const pair = (far) => [[qx - far, qy], [qx + far, qy]];
  await fingers("touchStart", [pair(30)[0]]);
  await fingers("touchStart", pair(30));
  for (let i = 1; i <= 8; i++) await fingers("touchMove", pair(30 + 4 * i));
  await fingers("touchEnd", []);
  await e.idle();
  assert(await wide() > 1.6 * size, `circle ${size} to ${await wide()}`);
  assert.equal(await page.locator("#zoom").textContent(), zoomed);
  const large = await wide(), [gx, gy] = await centre(".grip");
  await fingers("touchStart", [[gx, gy]]);
  for (let i = 1; i <= 5; i++) await fingers("touchMove", [[gx - 6 * i, gy - 6 * i]]);
  await fingers("touchEnd", []);
  await e.idle();
  assert(Math.abs(large - (await wide()) - 2 * 30 * Math.SQRT2) < 8, `circle ${large} to ${await wide()}`);
  await e.tap("Delete point");
  await e.idle();
  assert.equal(await e.pixels(), start);
  await e.tap("Done");
  // Fit and 100 %.
  await e.tap("Fit / 100 %");
  assert.equal(await page.locator("#zoom").textContent(), "100 %");
  await e.tap("Fit / 100 %");
  assert.notEqual(await page.locator("#zoom").textContent(), "100 %");
  await page.context().close();
}

/** The way to stronger colours after a start by hand. */
async function colours(file) {
  const page = await window({ viewport: { width: 1280, height: 854 }, hasTouch: true, isMobile: true });
  await open(page, file);
  const e = editor(page), sum = async () => (await e.average()).reduce((a, b) => a + b);
  await page.getByRole("button", { name: "Stretch by hand" }).click();
  const recorded = await sum();
  // A tool that can hardly show its effect says what comes first.
  await e.show("actions");
  await e.tap("Stronger colours");
  await visible(page, "the picture is still dark");
  await e.go("Undo");
  // Auto brings the light of a dark picture.
  await e.show("levels");
  await e.tap("Auto");
  assert((await sum()) > 2 * recorded + 20, `${recorded} to ${await sum()}`);
  assert(await page.locator("#keep-colours").isChecked());
  await e.tap("Apply");
  const before = await e.pixels();
  await e.show("actions");
  for (const name of ["Stronger colours", "Warmer", "Cooler"]) {
    await e.tap(name);
    assert.notEqual(await e.pixels(), before, name);
    await e.go("Undo");
    assert.equal(await e.pixels(), before);
  }
  // A pass from an older version keeps its colours with the blend mode. The switch shows and ends that.
  const blend = page.locator("#layer-blend"), pass = page.getByRole("button", { name: /^Levels .*RGB/ });
  await e.show("layers");
  await pass.click();
  await blend.selectOption("light");
  await page.getByRole("button", { name: "Open in Levels" }).click();
  assert(await page.locator("#keep-colours").isChecked());
  await page.locator("label").filter({ hasText: "Keep the colours" }).click();
  assert(!(await page.locator("#keep-colours").isChecked()));
  await e.tap("Apply");
  await e.show("layers");
  await pass.click();
  assert.equal(await blend.inputValue(), "normal");
  await e.show("actions");
  await e.tap("Stronger colours");
  await e.show("layers");
  const all = await e.pixels();
  await page.locator("#effect-only").selectOption({ label: "Only blues" });
  assert.notEqual(await e.pixels(), all);
  await shot(page, "colours");
  await page.context().close();
}

/** A large picture of Orion with the real stars. Close to it, the editor shows the pixels of the full file, and
 *  deblur makes its stars smaller. The star map finds the place. */
async function orion(file) {
  const page = await window({ viewport: { width: 1440, height: 900 } });
  await open(page, file);
  await page.getByRole("button", { name: "Automatic The app" }).click();
  const e = editor(page), detail = page.locator("#pixels");
  const sharp = () => detail.evaluate((c) => {
    const d = c.getContext("2d").getImageData(0, 0, c.width, c.height).data;
    let sum = 0;
    for (let i = 4; i < d.length; i += 4) sum += Math.abs(d[i + 1] - d[i - 3]);
    return sum / (d.length / 4);
  });
  assert(!(await detail.isVisible()));
  await page.keyboard.press("1");
  await detail.waitFor({ timeout: 20_000 });
  await shot(page, "near");
  const [before, box] = [await sharp(), await detail.boundingBox()];
  // One pixel of the file is one pixel of the screen.
  assert(Math.abs(box.width - (await detail.evaluate((c) => c.width))) < 2, JSON.stringify(box));
  const place = await page.evaluate(() => {
    const at = (id) => document.querySelector(id).getContext("2d"), d = at("#pixels").canvas, v = at("#view").canvas, a = d.getBoundingClientRect(), b = v.getBoundingClientRect();
    // The same part of the small picture, at the size of the sharp one.
    const c = document.createElement("canvas");
    [c.width, c.height] = [d.width >> 3, d.height >> 3];
    const g = c.getContext("2d"), read = () => g.getImageData(0, 0, c.width, c.height).data.filter((_, i) => i % 4 === 1);
    g.drawImage(d, 0, 0, c.width, c.height);
    const one = read(), k = v.width / b.width;
    g.drawImage(v, (a.left - b.left) * k, (a.top - b.top) * k, a.width * k, a.height * k, 0, 0, c.width, c.height);
    const two = read(), mean = (x) => x.reduce((s, y) => s + y, 0) / x.length, [m, n] = [mean(one), mean(two)];
    const sum = (f) => one.reduce((s, _, i) => s + f(one[i] - m, two[i] - n), 0);
    return { same: sum((p, q) => p * q) / Math.sqrt(sum((p) => p * p) * sum((_, q) => q * q)), level: m - n };
  });
  assert(place.same > 0.9 && Math.abs(place.level) < 4, JSON.stringify(place));
  await e.show("base");
  await page.locator("#deblur").fill("1");
  await e.idle();
  await page.waitForFunction((old) => {
    const c = document.querySelector("#pixels");
    if (c.hidden) return false;
    const d = c.getContext("2d").getImageData(0, 0, c.width, c.height).data;
    let sum = 0;
    for (let i = 4; i < d.length; i += 4) sum += Math.abs(d[i + 1] - d[i - 3]);
    return sum / (d.length / 4) !== old;
  }, before, { timeout: 20_000 });
  await shot(page, "near-deblur");
  await page.keyboard.press("0");
  await detail.waitFor({ state: "hidden" });

  // The haze around the Milky Way is gone without a touch, and its slider brings it back.
  const haze = page.locator("#haze");
  await page.waitForFunction(() => document.querySelector("#haze")?.checkVisibility() && !document.querySelector("#haze").disabled, null, { timeout: 30_000 });
  assert.equal(await haze.inputValue(), "1");
  const drawn = () => page.evaluate(() => document.querySelector("#view").toDataURL());
  const even = await drawn();
  await haze.fill("0");
  await e.idle();
  assert.notEqual(await drawn(), even);
  await haze.fill("1");
  await e.idle();
  assert.equal(await drawn(), even);

  await page.locator("#map").click();
  await page.locator("#map-on").click();
  await page.locator("#starmap").waitFor({ timeout: 30_000 });
  await page.keyboard.press("Escape");
  await page.locator("#map").click();
  await visible(page, /Orion.* Centre 5 h 36 min, −2\.0°/);
  await page.keyboard.press("Escape");
  await shot(page, "star-map");
  await page.context().close();
}

/** The star map belongs to the picture and to the switch, also when the search ends late. The saved map has the crop
 *  of the saved picture. */
async function mapFaults(file) {
  const page = await window({ viewport: { width: 1440, height: 900 } });
  const e = editor(page), over = (worker) => new Promise((done) => worker.on("close", done));
  // Starts the search and returns while it runs. `done` waits for the end of its worker.
  // The removal of haze has already searched the place in the sky. Without its answer, the map searches again.
  // The state can still name the picture before this one, so its folder has to be a new one.
  let last = "";
  const search = async () => {
    const folder = await page.waitForFunction(async (last) => {
      const root = await navigator.storage.getDirectory(), { result } = JSON.parse(await (await (await (await root.getDirectoryHandle("state")).getFileHandle("state.json")).getFile()).text());
      if (result.dir === last) return false;
      const folder = await root.getDirectoryHandle(result.dir);
      if (!(await folder.getFileHandle("haze.json").catch(() => undefined))) return false;
      await folder.removeEntry("sky.json").catch(() => {});
      return result.dir;
    }, last);
    last = await folder.jsonValue();
    await page.locator("#map").click();
    // The message can be gone after some tenths of a second, so the tap itself reads it.
    const [end, message] = await Promise.all([
      page.waitForEvent("worker").then((worker) => ({ done: over(worker) })),
      page.locator("#map-on").evaluate((button) => (button.click(), document.querySelector("#say").textContent)),
    ]);
    assert.equal(message, "Finding the place in the sky");
    return end;
  };
  await open(page, file);
  await page.getByRole("button", { name: "Automatic The app" }).click();
  await e.idle();
  // Off again before the search ends.
  const first = await search();
  await page.locator("#map-on").click();
  await first.done;
  await e.idle();
  assert(!(await page.locator("#starmap").isVisible()), "the switch is off");
  // The user leaves the picture during the search.
  await open(page, file);
  const second = await search();
  await page.keyboard.press("Escape");
  await open(page, file);
  await second.done;
  assert(!(await page.locator("#starmap").isVisible()), "a new picture starts without a map");

  await (await search()).done;
  await page.keyboard.press("Escape");
  await page.locator("#starmap").waitFor();
  await e.tap("Crop");
  await e.drag(page.locator('[data-corner="lt"]'), [0.5, 0.5], [5, 5]);
  await page.locator("#frame").fill("0.4");
  const save = async () => {
    await page.locator("#save").click();
    const [download] = await Promise.all([page.waitForEvent("download", { timeout: 60_000 }), page.getByText("Save JPEG with star map").click()]);
    return readFileSync(await download.path());
  };
  const during = await save();
  await e.tap("Apply");
  await e.idle();
  assert(during.equals(await save()), "the open crop tool does not move the map");
  // The crop belongs to the photo, so the automatic look keeps it.
  const size = await e.size();
  await e.show("base");
  await page.locator("#stretch").fill("0.9");
  await e.tap("Reset to automatic");
  assert.deepEqual(await e.size(), size);
  await page.context().close();
}

/** A 16-bit TIFF file without a colour profile. `value` gives the light of a pixel from 0 to 1. */
function plainTiff(width, height, value) {
  const tags = [[256, 4, 1, width], [257, 4, 1, height], [258, 3, 3, 8], [259, 3, 1, 1], [262, 3, 1, 2], [273, 4, 1, 14], [277, 3, 1, 3], [278, 4, 1, height], [279, 4, 1, width * height * 6]];
  const start = 14 + width * height * 6, out = Buffer.alloc(start + 2 + 12 * tags.length + 4);
  out.write("II");
  out.writeUInt16LE(42, 2);
  out.writeUInt32LE(start, 4);
  for (const k of [8, 10, 12]) out.writeUInt16LE(16, k);
  for (let i = 0; i < width * height; i++) for (let c = 0; c < 3; c++) out.writeUInt16LE(Math.max(0, Math.min(65535, Math.round(65535 * value(i % width, Math.floor(i / width))))), 14 + 6 * i + 2 * c);
  out.writeUInt16LE(tags.length, start);
  tags.forEach(([tag, type, count, v], i) => {
    const at = start + 2 + 12 * i;
    out.writeUInt16LE(tag, at);
    out.writeUInt16LE(type, at + 2);
    out.writeUInt32LE(count, at + 4);
    out.writeUInt32LE(v, at + 8);
  });
  return out;
}

/** The removal of haze after a search without a network, and with a snapshot of an older version. */
async function hazeFaults(sky, other) {
  const page = await window({ viewport: { width: 1440, height: 900 }, serviceWorkers: "block" });
  const e = editor(page);
  const again = async () => {
    await page.goto(address);
    await page.getByText("Continue with last picture").click();
    await e.idle();
  };
  /** Name of the folder and content of the saved answer. */
  const answer = () => page.evaluate(async () => {
    const root = await navigator.storage.getDirectory(), read = async (dir, name) => (await (await dir.getFileHandle(name)).getFile()).text();
    const { result } = JSON.parse(await read(await root.getDirectoryHandle("state"), "state.json"));
    return [result.dir, await read(await root.getDirectoryHandle(result.dir), "haze.json").catch(() => undefined)];
  });
  const until = async (done) => {
    for (let i = 0; !(await done()); i++) {
      assert(i < 300, "the search for haze ends");
      await page.waitForTimeout(100);
    }
  };

  // This picture needs the faint stars. Without them the search stays open, and the next visit repeats it.
  let missed = 0;
  await page.route("**/stars-deep*", (route) => (missed++, route.abort()));
  await open(page, other);
  await until(() => missed);
  await until(() => page.workers().length === 1);
  assert.equal((await answer())[1], undefined);
  await page.unroute("**/stars-deep*");
  await again();
  await until(async () => (await answer())[1] === "null");

  // A snapshot of an older version keeps its picture, which has the haze.
  await open(page, sky);
  await page.getByRole("button", { name: "Automatic The app" }).click();
  await e.show("base");
  await until(() => page.locator("#haze").isEnabled());
  const [dir] = await answer();
  // The page saves the look when it ends.
  await again();
  await page.evaluate((dir) => {
    const look = JSON.parse(localStorage.getItem(`look ${dir}`));
    delete look.haze;
    localStorage.setItem(`snapshots ${dir}`, JSON.stringify([{ name: "Old state", look }]));
  }, dir);
  await again();
  await e.show("base");
  assert.equal(await page.locator("#haze").inputValue(), "1");
  await e.tap("Old state");
  assert.equal(await page.locator("#haze").inputValue(), "0");

  // With too little dark sky, the slider is off and says why.
  await page.evaluate(async (dir) => {
    const folder = await (await navigator.storage.getDirectory()).getDirectoryHandle(dir);
    const file = await (await folder.getFileHandle("haze.json")).createWritable();
    await file.write('"crowded"');
    await file.close();
  }, dir);
  await again();
  await e.show("base");
  await visible(page, "There is too little dark sky beside it");
  assert(await page.locator("#haze").isDisabled());
  await page.context().close();
}

/** 16-bit photos can hold the light itself. The app asks once, and the answer reaches the measurement. */
async function linearPhotos() {
  let seed = 7;
  const random = () => (seed = (seed * 16807) % 2147483647) / 2147483647;
  const stars = Array.from({ length: 90 }, () => [20 + 440 * random(), 20 + 320 * random(), 0.05 + 0.5 * random()]);
  const files = Array.from({ length: 5 }, (_, k) => {
    const light = new Float32Array(480 * 360).map(() => 0.02 + 0.002 * (random() + random() + random() - 1.5));
    for (const [x, y, v] of stars) {
      for (let j = Math.round(y) - 6; j <= y + 6; j++) for (let i = Math.round(x) - 6; i <= x + 6; i++) light[j * 480 + i] += v * Math.exp(-((i - x - 0.7 * k) ** 2 + (j - y - 0.4 * k) ** 2) / 3.5);
    }
    return { name: `sky${k}.tif`, mimeType: "image/tiff", buffer: plainTiff(480, 360, (x, y) => light[y * 480 + x]) };
  });
  for (const [answer, low, high] of [["Linear stack", 0.018, 0.022], ["Stretched picture", 0.001, 0.003]]) {
    const page = await window({ viewport: { width: 1440, height: 900 } });
    await page.setInputFiles("#files", files);
    await visible(page, "Is this picture stretched?");
    await page.getByRole("button", { name: answer }).click();
    await finished(page);
    await onward(page);
    await editor(page).idle();
    const [{ values }, sky] = await page.evaluate(async () => {
      const root = await navigator.storage.getDirectory();
      const read = async (dir, name) => JSON.parse(await (await (await (await root.getDirectoryHandle(dir)).getFileHandle(name)).getFile()).text());
      const { result } = await read("state", "state.json");
      return [result.measured, (await read(result.measured.dir, "analyses.json"))[0].sky[1]];
    });
    assert(values === (answer === "Linear stack" ? "light" : "display") && sky > low && sky < high, `${answer}: ${values}, sky ${sky}`);
    await page.context().close();
  }
}

/** Darks also work when the first photos do not open. Without its workers the app says so and does not wait. */
async function badFiles(folder, darks) {
  const list = (dir, n) => readdirSync(dir).sort().slice(0, n).map((name) => ({ name, mimeType: "", buffer: readFileSync(join(dir, name)) }));
  const page = await window({ viewport: { width: 1440, height: 900 } });
  await page.setInputFiles("#first-dark", darks);
  await page.setInputFiles("#files", [...Array.from({ length: 6 }, (_, i) => ({ name: `a${i}.dng`, mimeType: "", buffer: Buffer.from("not a photo") })), ...list(folder, 8)]);
  await finished(page);
  await onward(page);
  await editor(page).idle();
  assert.match(await page.locator("#facts").textContent(), /of 14 photos/);
  await page.context().close();

  const other = await browser.newContext();
  const dead = await other.newPage();
  await other.route(/worker-.*\.js/, (route) => route.abort());
  await dead.goto(address);
  await dead.locator("#landing").waitFor();
  await dead.setInputFiles("#files", list(folder, 8));
  await dead.locator("#problem").waitFor({ timeout: 20_000 });
  await other.close();
}

/** The screen while the app stacks: the picture grows, and the instruments show measured values. */
async function live(page) {
  await page.waitForFunction(() => /times lower/.test(document.querySelector("#noise-now").textContent) && document.querySelector("#drift-now").textContent);
  const seen = await page.evaluate(() => {
    const drawn = (id) => {
      const c = document.querySelector(id), d = c.getContext("2d").getImageData(0, 0, c.width, c.height).data;
      return d.filter((v, i) => i % 4 === 1 && v > 60).length / (d.length / 4);
    };
    return { picture: drawn("#live"), callouts: drawn("#callouts"), noise: parseFloat(document.querySelector("#noise-now").textContent), needle: !document.querySelector("#needle").hidden, wide: document.documentElement.scrollWidth <= innerWidth };
  });
  assert(seen.picture > 0.001 && seen.callouts > 0.0005 && seen.noise > 1.2 && seen.needle && seen.wide, JSON.stringify(seen));
  // The keyboard reads the values of one photo.
  await page.locator("#scale").focus();
  await page.keyboard.press("Home");
  await page.keyboard.press("ArrowRight");
  await page.waitForFunction(() => /star width \d\.\d+ px, sky/.test(document.querySelector("#scale").getAttribute("aria-valuetext")));
  await page.locator("#scale").blur();
}

/** The table of all photos. Leaves three photos out and chooses the base photo. */
async function table(page) {
  await page.locator("#open-photos").click();
  const box = page.getByRole("dialog", { name: "Photos" }), rows = box.locator(".list .line"), title = box.locator(".hd p");
  const total = raw.length;
  assert.equal(await rows.count(), total);
  await title.getByText(`${total - 1} of ${total} in the stack`).waitFor();
  // The widest stars come first, and an unreadable file comes last.
  await box.getByRole("button", { name: "Star width" }).click();
  const widths = (await box.locator('.v[data-key="width"]').allTextContents()).map(parseFloat);
  assert(Number.isNaN(widths.pop()) && widths.every((v, i) => !i || v <= widths[i - 1]), `${widths}`);
  // The worst ones by the chosen value go out, and come back.
  for (const name of ["One photo more", "One photo more", "One photo more", "One photo less"]) await box.getByRole("button", { name }).click();
  await title.getByText(`${total - 3} of ${total} in the stack`).waitFor();
  assert.deepEqual(await rows.locator(".why").evaluateAll((all) => all.slice(0, 3).map((w) => w.textContent)), ["Left out by you", "Left out by you", ""]);
  await rows.nth(5).getByRole("checkbox").click();
  assert(!(await rows.nth(5).getByRole("checkbox").isChecked()));
  await title.getByText(`${total - 4} of ${total} in the stack`).waitFor();
  const base = rows.nth(8).getByRole("radio");
  await base.click();
  assert(await base.isChecked());
  assert(await page.evaluate(() => document.querySelector(".photos").scrollWidth <= innerWidth));
  await shot(page, "photos");
  const name = await rows.nth(8).locator(".name b").textContent();
  await box.getByRole("button", { name: "Close table" }).click();
  return name;
}

/** A stretch by hand in many passes, and every tool, on a tablet. */
async function tablet(file) {
  const page = await window({ viewport: { width: 1280, height: 854 }, hasTouch: true, isMobile: true });
  const e = editor(page);
  await open(page, file);
  await e.fits();
  await page.getByRole("button", { name: "Stretch by hand" }).click();
  const dark = await e.average();

  // Sliders that need the automatic curve are not there. A button adds the layer that does the same.
  await e.show("base");
  assert(!(await page.locator("#stretch").isVisible()));
  await page.getByRole("region", { name: "Base settings" }).getByRole("button", { name: "Bright cores" }).click();
  await e.idle();
  await e.show("layers");
  assert.deepEqual(await e.layers(), ["Bright core", "Base"]);
  await e.go("Undo");
  await e.show("curves");

  // Pass after pass: each one works on the result of the last one, and lifts the picture further.
  await page.getByRole("button", { name: "Arcsinh 100:" }).click();
  const first = await e.average();
  assert(first.every((v, c) => v > dark[c] + 5), `${dark} to ${first}`);
  await page.getByRole("button", { name: "Apply and next pass" }).click();
  assert.equal(await page.locator("section.levels").count(), 1);
  await e.idle();
  await shot(page, "tablet-levels");
  await e.fits();
  // The black handle moves with a finger, and only darkens.
  await e.drag(page.locator(".track .h0"), [0.5, 0.5], [1.2, 0.5]);
  const black = Number(await page.locator("#level-0").inputValue());
  assert(black > 5, `black point ${black}`);
  const second = await e.average();
  assert(second.every((v, c) => v < first[c]), `${first} to ${second}`);
  // A tap right after a quick drag of the picture counts. The browser must not take the drag for a scroll.
  const finger = await page.context().newCDPSession(page);
  const touch = (type, ...touchPoints) => finger.send("Input.dispatchTouchEvent", { type, touchPoints });
  await touch("touchStart", { x: 300, y: 400 });
  for (let x = 316; x <= 500; x += 16) {
    await page.waitForTimeout(16);
    await touch("touchMove", { x, y: 400 });
  }
  await touch("touchEnd");
  await page.locator("section.levels").getByRole("button", { name: "Red", exact: true }).tap();
  assert.equal(await page.locator("section.levels").getByRole("button", { name: "Red", exact: true }).getAttribute("aria-pressed"), "true");
  await page.locator("section.levels").getByRole("button", { name: "All", exact: true }).tap();
  // Undo and redo work inside the pass. The preview switch shows the picture without it.
  await e.go("Undo");
  assert.deepEqual(await e.average(), first);
  await e.go("Redo");
  assert.deepEqual(await e.average(), second);
  await e.tap("Preview");
  assert.deepEqual(await e.average(), first);
  await e.tap("Preview");

  // Levels are saved under a name and used again in a later pass.
  await e.tap("Save these settings as a preset");
  await page.getByLabel("Name", { exact: true }).fill("Orion black");
  await page.locator("#pop").getByRole("button", { name: "Save" }).click();
  await page.getByRole("button", { name: "Apply and next pass" }).click();
  await page.getByRole("button", { name: "Arcsinh 10:" }).click();
  const third = await e.average();
  assert(third.every((v, c) => v > second[c]), `${second} to ${third}`);
  await page.getByRole("button", { name: "Apply and next pass" }).click();
  await page.getByRole("button", { name: "Presets" }).click();
  await page.getByRole("button", { name: "Orion black", exact: true }).click();
  assert.equal(Number(await page.locator("#level-0").inputValue()), black);
  assert((await e.average()).every((v, c) => v < third[c]));
  // Auto brings the sky back to a dark grey, without black pixels.
  await e.tap("Apply");
  await e.show("levels");
  await e.tap("Auto");
  const grey = await e.average();
  assert(grey.every((v) => v > 10 && v < 30), `${grey}`);
  await e.tap("Apply");
  assert.deepEqual(await e.passes(), ["As recorded", "1. Curves", "2. Levels", "3. Curves", "4. Levels", "5. Levels"]);
  await shot(page, "tablet-passes");

  // Any pass opens again with its own histogram, and keeps the later passes.
  await page.locator(".pass").nth(1).click();
  const before = await e.average();
  await page.getByRole("button", { name: "Arcsinh 300:" }).click();
  assert.notDeepEqual(await e.average(), before);
  await e.tap("Cancel");
  assert.deepEqual(await e.average(), before);

  // One colour changes alone. A picture update that ends now must not remove the typed number.
  await e.show("levels");
  await e.tap("Red");
  await page.locator("#level-1").fill("2.5");
  await e.tap("Mark clipped areas");
  await e.idle();
  assert.equal(await page.locator("#level-1").inputValue(), "2.5");
  await e.tap("Mark clipped areas");
  await page.locator("#level-1").blur();
  const red = await e.average();
  assert(red[0] > before[0] + 5 && Math.abs(red[1] - before[1]) < 0.1 && Math.abs(red[2] - before[2]) < 0.1, `${before} to ${red}`);
  // The picker makes the tinted sky neutral.
  const tinted = await e.tint(500, 620);
  await e.tap("Tap empty sky: it becomes dark and neutral");
  await page.mouse.click(500, 620);
  await page.waitForFunction(() => document.querySelector("#stage").dataset.tool === "hand");
  const picked = await e.tint(500, 620);
  await shot(page, "tablet-picked");
  assert(tinted > 5 && Math.abs(picked) < 0.4 * tinted, `${tinted} to ${picked}`);
  await e.tap("Cancel");
  // The complete stretch in one pass.
  await e.show("levels");
  await page.getByRole("button", { name: "Presets" }).click();
  await e.tap("Full automatic stretch");
  await e.idle();
  await e.tap("Cancel");

  // A curve point moves with a finger. The hyperbolic stretch lifts the picture.
  await e.show("curves");
  await e.drag(page.locator(".graph canvas"), [0.5, 0.5], [0.5, 0.25]);
  assert(Math.abs(Number(await page.locator("#curve-1").inputValue()) - 191) < 6);
  assert((await e.average()).every((v, c) => v > before[c]));
  await shot(page, "tablet-curves");
  await e.tap("Delete point");
  assert.deepEqual(await e.average(), before);
  await e.tap("Cancel");
  await e.show("hyperbolic");
  await e.tap("Auto");
  assert((await e.average()).every((v, c) => v > before[c]));
  await e.fits();
  await shot(page, "tablet-hyperbolic");
  await e.tap("Cancel");

  // An action adds layers. Each one can be hidden, moved, changed and deleted.
  await e.show("actions");
  await e.tap("Enhance nebulae, reduce stars");
  await e.idle();
  await e.show("layers");
  const names = ["Smaller stars", "Nebula detail and colour", "Levels", "Levels", "Curves", "Levels", "Curves", "Base"];
  assert.deepEqual(await e.layers(), names);
  await e.fits();
  await shot(page, "tablet-layers");
  assert.notDeepEqual(await e.average(), before);
  await e.tap("Hide Smaller stars");
  await e.tap("Hide Nebula detail and colour");
  assert.deepEqual(await e.average(), before);
  await e.tap("Move layer down");
  assert.deepEqual((await e.layers()).slice(0, 2), ["Nebula detail and colour", "Smaller stars"]);
  await page.locator(".ly .grab").first().scrollIntoViewIfNeeded();
  await e.drag(page.locator(".ls"), [0.95, 0.05], [0.95, 0.24]);
  assert.deepEqual((await e.layers()).slice(0, 2), names.slice(0, 2));

  // The history returns to any step. A snapshot keeps a state under a name.
  await e.show("history");
  await e.tap("Keep this state under a name");
  await page.getByLabel("Name", { exact: true }).fill("Two hidden");
  await page.locator("#pop").getByRole("button", { name: "Save" }).click();
  await page.locator("#steps").getByRole("button", { name: "As recorded" }).click();
  assert.deepEqual(await e.average(), dark);
  assert.deepEqual(await e.passes(), ["As recorded"]);
  await e.tap("Two hidden");
  assert.deepEqual(await e.average(), before);
  await shot(page, "tablet-history");

  // Crop with a handle, a shape and a turn. The full picture returns while the tool is open.
  const full = await e.size();
  await e.tap("Crop");
  await e.drag(page.locator('[data-corner="lt"]'), [0.5, 0.5], [3, 3]);
  await e.fits();
  await shot(page, "tablet-crop");
  await e.tap("Apply");
  const cropped = await e.size();
  assert(cropped[0] < full[0] * 0.95 && cropped[1] < full[1] * 0.95, `crop ${full} to ${cropped}`);
  await e.tap("Crop");
  await e.tap("1:1");
  await e.tap("Apply");
  const square = await e.size();
  assert(Math.abs(square[0] - square[1]) < 3, `${square}`);

  // Paint and lasso limit a layer, also after a turn and with a border.
  await e.tap("Crop");
  await e.tap("Quarter turn");
  await page.locator("#frame").fill("0.5");
  await e.tap("Apply");
  await e.show("layers");
  await e.tap("Add layer");
  await page.locator("#pop").getByRole("button", { name: "Single colour" }).click();
  assert.equal((await e.layers())[0], "Single colour");
  const plain = [await e.at(0.35, 0.35), await e.at(0.7, 0.7)];
  await page.locator("#effect-negative").check();
  await e.tap("Paint in");
  await e.fits();
  await e.drag(page.locator("#sheet"), [0.3, 0.35], [0.4, 0.35]);
  const painted = [await e.at(0.35, 0.35), await e.at(0.7, 0.7)];
  await shot(page, "tablet-paint");
  assert(painted[0] > plain[0] + 60, `${plain} to ${painted}`);
  await e.tap("Lasso");
  await e.drag(page.locator("#sheet"), [0.6, 0.6], [0.8, 0.6], [0.8, 0.8], [0.6, 0.8]);
  await e.tap("Done");
  const inside = await e.at(0.7, 0.7);
  assert(inside > plain[1] + 60, `${plain[1]} to ${inside}`);
  await shot(page, "tablet-lasso");

  // A saved look returns the layers without the paint.
  await e.show("base");
  await e.tap("Save this look");
  await page.getByLabel("Name", { exact: true }).fill("Mine");
  await page.locator("#pop").getByRole("button", { name: "Save" }).click();
  await e.tap("Reset to automatic");
  await e.tap("Mine");
  assert.equal((await e.layers()).length, 0);
  assert((await e.passes()).length === 9);

  // Comparison with the picture as opened while the button is held.
  await page.locator("#compare").focus();
  await page.keyboard.down("Space");
  assert(await page.locator("#before").isVisible());
  await page.keyboard.up("Space");
  assert(!(await page.locator("#before").isVisible()));

  // The tablet turns.
  await page.setViewportSize({ width: 854, height: 1280 });
  for (const panel of ["levels", "curves", "hyperbolic", "layers", "actions", "base", "history", "info"]) {
    if ((await page.locator(`[data-panel=${panel}]`).getAttribute("aria-expanded")) !== "true") await e.show(panel);
    await e.idle();
    await e.fits();
    await shot(page, `upright-${panel}`);
  }
  await page.context().close();
}

/** Mouse and keyboard, with the fixed panels of a large screen. */
async function computer(file) {
  const page = await window({ viewport: { width: 1440, height: 900 } });
  const e = editor(page);
  await open(page, file);
  await e.fits();
  await page.getByRole("button", { name: "Stretch by hand" }).click();
  await e.idle();
  assert.equal(await page.locator("#dock section").count(), 3);
  await page.getByRole("button", { name: "Arcsinh 10:" }).click();
  await page.locator(".graph canvas").focus();
  await page.keyboard.press("Shift+Enter");
  assert.equal(await page.locator("section.levels").count(), 1);
  await page.keyboard.press("u");
  await e.idle();
  await page.locator(".track .h0").focus();
  await page.keyboard.press("ArrowRight");
  await page.keyboard.press("Enter");
  assert.deepEqual(await e.passes(), ["As recorded", "1. Curves", "2. Levels", "3. Levels"]);
  await page.keyboard.press("Control+z");
  await e.idle();
  assert.equal((await e.passes()).length, 3);
  await page.keyboard.press("Control+Shift+z");
  await e.idle();
  assert.equal((await e.passes()).length, 4);
  // The colour under the mouse.
  await page.locator("#stage").hover();
  assert.match(await page.locator("#dock .val").first().textContent(), /R \d+G \d+B \d+\d+, \d+/);
  await shot(page, "computer");
  await e.fits();
  await page.setViewportSize({ width: 1920, height: 1080 });
  await page.locator("#side").getByRole("button", { name: "Make stars smaller" }).click();
  await e.idle();
  await page.locator("#effect-size").waitFor();
  await e.fits();
  await shot(page, "computer-wide");
  // The edits come back after the page was closed.
  const kept = await e.pixels();
  await page.reload();
  // The address names the editor, so the picture opens again at once.
  await page.locator("#result").waitFor();
  await e.idle();
  assert.equal(await e.pixels(), kept);
  await page.goBack();
  await page.waitForFunction(() => document.querySelector("#shown").naturalWidth > 300);
  await page.getByText("Continue with last picture").click();
  await e.idle();
  assert.equal(await e.pixels(), kept);
  await page.context().close();
}

/** The stars go away, passes change the nebula, and the stars come back. */
async function starsApart(file) {
  const page = await window({ viewport: { width: 1280, height: 854 }, hasTouch: true, isMobile: true });
  const e = editor(page);
  await open(page, file);
  const bright = () => e.read((d) => {
    let n = 0;
    for (let i = 0; i < d.length; i += 4) if (d[i + 1] > 200) n++;
    return n;
  });
  const start = await e.average(), stars = await bright();
  assert(stars > 20, `${stars} bright pixels`);
  await e.show("actions");
  await e.tap("Edit without the stars");
  assert.deepEqual(await e.passes(), ["Automatic base", "1. Stars away", "2. Stars back"]);
  const same = await e.average();
  assert(same.every((v, c) => Math.abs(v - start[c]) < 0.7), `${start} to ${same}`);
  await e.show("layers");
  await page.getByRole("button", { name: "Hide Stars back" }).click();
  assert(await bright() < 0.2 * stars, `${await bright()} of ${stars}`);
  await page.getByRole("button", { name: "Show Stars back" }).click();
  // A new pass goes below the stars.
  await e.show("curves");
  await page.getByRole("button", { name: "Arcsinh 10:" }).click();
  await e.idle();
  assert.deepEqual(await e.passes(), ["Automatic base", "1. Stars away", "2. Curves", "3. Stars back"]);
  await e.tap("Apply");
  await e.idle();
  assert.deepEqual(await e.passes(), ["Automatic base", "1. Stars away", "2. Curves", "3. Stars back"]);
  // A tool for stars goes above them although "Curves" is selected, and a later pass still goes below.
  await e.show("actions");
  await e.tap("Star spikes");
  assert.deepEqual(await e.passes(), ["Automatic base", "1. Stars away", "2. Curves", "3. Stars back", "4. Star spikes"]);
  await e.show("curves");
  await page.getByRole("button", { name: "Arcsinh 10:" }).click();
  await e.idle();
  await e.tap("Apply");
  await e.idle();
  assert.deepEqual(await e.passes(), ["Automatic base", "1. Stars away", "2. Curves", "3. Curves", "4. Stars back", "5. Star spikes"]);
  while (await page.getByRole("button", { name: /^Undo ./ }).isEnabled().catch(() => false)) await e.go("Undo");
  await e.show("actions");
  await e.tap("Isolate the Milky Way");
  assert.deepEqual(await e.passes(), ["Automatic base", "1. Stars away", "2. Haze beside the Milky Way", "3. Grey sky beside it", "4. Milky Way contrast", "5. Stars back"]);
  await e.go("Undo");
  await e.tap("Deep nebula, stars apart");
  await e.fits();
  assert.equal((await e.passes()).length, 7);
  await shot(page, "tablet-stars-apart");
  await page.context().close();
}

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
  await shot(page, "landing");
  await start(page);
  await shot(page, "home");

  // The drawn example gets less noise with more photos.
  const grain = () => page.evaluate(() => {
    const c = document.querySelector("#example"), d = c.getContext("2d").getImageData(0, 0, c.width, c.height).data;
    let sum = 0;
    for (let i = 5; i < d.length; i += 4) sum += Math.abs(d[i] - d[i - 4]);
    return sum;
  });
  await page.locator("#photos-in-example").fill("0");
  const loud = await grain();
  await page.locator("#photos-in-example").fill("8");
  assert((await grain()) < 0.5 * loud);

  // Two photos are not a session. The settings that differ stay readable while they are closed.
  await page.setInputFiles("#files", photos.filter((p) => p.endsWith(".dng")).slice(1, 3));
  await visible(page, "Two photos are too few");
  await page.locator("#stacking > summary").click();
  await page.locator("#stacking").getByText("Exact settings").click();
  await page.locator("#first-rejection").selectOption("exact");
  await page.locator("#first-size").selectOption({ index: 1 });
  await page.getByText(/limits 5 and 5 sigma, half size/).waitFor();
  assert(await page.evaluate(() => document.documentElement.scrollWidth <= innerWidth));
  await shot(page, "settings");
  await page.locator("#first-rejection").selectOption("standard");
  await page.locator("#first-size").selectOption({ index: 0 });

  // Stop returns to the start without an error message.
  await page.setInputFiles("#files", photos);
  await page.locator("#stop").click();
  await page.locator("#home").waitFor();
  assert(!(await page.locator("#problem").isVisible()));

  // The browser ends the page in the middle of stacking.
  await page.setInputFiles("#files", photos);
  await visible(page, "Adding the photos");
  await page.waitForFunction(() => parseInt(document.querySelector("#count").textContent) > 50);
  await live(page);
  assert.match(await page.locator("#rejects").textContent(), /broken\.dng: Not a readable photo/);
  await shot(page, "work");
  await page.close({ runBeforeUnload: false });

  page = await visit();
  await visible(page, "Unfinished stack");
  await page.getByRole("button", { name: /^Unfinished stack, \d+% complete/ }).click();
  await page.locator("#unfinished").waitFor();
  await shot(page, "unfinished");
  const complete = Number((await page.locator("#unfinished-text").textContent()).match(/(\d+)%/)[1]);
  assert(complete > 0, "the checkpoint must hold part of the work");
  await page.setInputFiles("#again", photos.slice(0, 20));
  await visible(page, "not in the selection");
  await page.setInputFiles("#again", photos);
  // The live view also works in the middle of a stack.
  await page.waitForFunction(() => document.querySelector("#live").width > 400 && document.querySelector("#drift-now").textContent);
  await shot(page, "resumed");
  await finished(page);
  // Both kinds of TIFF. The linear one opens in the editor like any other file.
  await page.getByRole("button", { name: "Download TIFF" }).click();
  const tiffs = [];
  for (const [name, bits] of [[/^16-bit/, 16], [/^32-bit linear/, 32]]) {
    const [file] = await Promise.all([page.waitForEvent("download"), page.getByRole("button", { name }).click()]);
    await visible(page, `The ${bits}-bit TIFF is in your downloads`);
    tiffs.push(readFileSync(await file.path()));
  }
  assert(tiffs.every((t) => t.readUInt16LE(0) === 0x4949) && tiffs[1].length > 1.9 * tiffs[0].length);
  await onward(page);
  let e = editor(page);
  await e.idle();
  console.log(`resumed at ${complete}% of stacking`);
  await shot(page, "result");
  assert.match(await page.locator("#facts").textContent(), new RegExp(`Made from ${raw.length - 1} of ${raw.length} photos`));
  assert.match(await page.locator("#result-rejects").textContent(), /broken\.dng: Not a readable photo/);

  // A base slider changes the picture. Undo, redo and reset work.
  await page.getByRole("button", { name: "Automatic The app" }).click();
  const automatic = await e.pixels();
  await page.locator("#stretch").fill("0.9");
  const lifted = await e.pixels();
  assert.notEqual(lifted, automatic);
  await shot(page, "base");
  await e.go("Undo");
  assert.equal(await e.pixels(), automatic);
  await e.go("Redo");
  assert.equal(await e.pixels(), lifted);
  await e.tap("Reset to automatic");
  assert.equal(await e.pixels(), automatic);
  await e.fits();

  // Files.
  const save = async (kind) => {
    await page.locator("#save").click();
    const [download] = await Promise.all([page.waitForEvent("download"), page.locator(`#pop [data-kind=${kind}]`).click()]);
    return readFileSync(await download.path());
  };
  const jpeg = await save("jpeg");
  assert.equal(jpeg.readUInt16BE(0), 0xffd8);
  const tiff = await save("tiff");
  const web = fits(await save("fits")), cli = fits(readFileSync(reference));
  // The pixels differ by rounding, and so do the noise and the sum of the pixels.
  const exact = ({ NOISER, NOISEG, NOISEB, PIXSUM, ...rest }) => rest;
  assert.deepEqual(exact(web.header), exact(cli.header));
  assert.match(web.header.PIXSUM, /^'[0-9a-f]{16}'$/);
  for (const name of ["NOISER", "NOISEG", "NOISEB"]) {
    const [a, b] = [web, cli].map((f) => Number(f.header[name]));
    assert(b > 0 && Math.abs(a / b - 1) < 1e-3, `${name}: ${a} and ${b}`);
  }
  assert(tiff.length > web.header.NAXIS1 * web.header.NAXIS2 * 6);

  // Frames enter in another order and in a resumed run, so only rounding may differ.
  const sorted = Float32Array.from(web.data, (v, i) => Math.abs(v - cli.data[i])).sort();
  const spread = Float32Array.from(cli.data).sort();
  const noise = (spread[(spread.length * 0.5) | 0] - spread[(spread.length * 0.16) | 0]);
  const [typical, high] = [0.5, 0.999].map((q) => sorted[(sorted.length * q) | 0] / noise);
  console.log(`difference from the command line: median ${typical.toExponential(1)}, 99.9% ${high.toExponential(1)} of the noise`);
  assert(typical < 0.001 && high < 0.5);

  await page.getByRole("button", { name: "File", exact: true }).click();
  await page.getByRole("button", { name: "Picture information" }).click();
  await page.getByText("Technical report").click();
  assert.match(await page.locator("#report").textContent(), /"camera"/);
  await page.getByRole("button", { name: "Close", exact: true }).click();

  const fitsFile = await save("fits");

  // The same photos become star trails without another measurement. The edits stay.
  await page.locator("#stretch").fill("0.3");
  await e.show("stack");
  await e.fits();
  const base = await table(page);
  const again = page.getByRole("region", { name: "Stacking" });
  await again.getByText("Star trails", { exact: true }).click();
  await shot(page, "again");
  await page.locator("#restack").click();
  await page.locator("#work").waitFor();
  await page.locator("#result").waitFor({ timeout: 120_000 });
  await e.idle();
  await shot(page, "trails");
  assert.match(await page.locator("#facts").textContent(), new RegExp(`^Star trails\\. Made from ${raw.length - 4} of ${raw.length} photos`));
  await e.show("stack");
  await page.locator("#open-photos").click();
  assert(await page.getByRole("radio", { name: `Base photo ${base}` }).isChecked());
  await page.getByRole("button", { name: "Close table" }).click();
  await e.show("base");
  assert.equal(await page.locator("#stretch").inputValue(), "0.3");
  assert(!(await page.locator("#stars").isVisible()), "trails have no star size");

  // The files open again as pictures: a JPEG, a 16-bit TIFF, the FITS stack and one RAW photo.
  const outputs = mkdtempSync(join(tmpdir(), "astro-files-"));
  for (const [name, bytes] of [["a.jpg", jpeg], ["linear.tif", tiffs[1]], ["b.tif", tiff], ["c.fits", fitsFile], ["d.dng", readFileSync(photos.find((p) => p.endsWith(".dng") && !p.endsWith("broken.dng")))]]) {
    writeFileSync(join(outputs, name), bytes);
    // An open pass of the last picture must not stop the next one.
    await page.locator("[data-panel=curves]").click();
    await page.getByRole("button", { name: "Arcsinh 10:" }).click();
    await open(page, join(outputs, name));
    assert.equal(await page.locator("#passes li").count(), 1);
    await shot(page, `open-${name}`);
  }
  await page.getByRole("button", { name: "Automatic The app" }).click();
  await page.getByRole("button", { name: "Nebula Small" }).click();
  await editor(page).idle();
  assert.equal((await save("jpeg")).readUInt16BE(0), 0xffd8);
  await page.getByRole("button", { name: "File", exact: true }).click();
  await page.getByRole("button", { name: "Start page" }).click();
  await page.setInputFiles("#picture", photos.find((p) => p.endsWith("broken.dng")));
  await visible(page, "This file could not be opened");

  await linearPhotos();
  if (process.env.ORION) await mapFaults(process.env.ORION);
  if (process.env.ORION) await hazeFaults(process.env.ORION, reference);
  if (process.env.LANDSCAPE && process.env.DARKS) await badFiles(process.env.LANDSCAPE, readdirSync(process.env.DARKS).map((n) => join(process.env.DARKS, n)));
  if (process.env.LANDSCAPE) await landscape(process.env.LANDSCAPE, process.env.DARKS);
  if (process.env.ORION) await orion(process.env.ORION);
  await colours(reference);
  await leftBar(reference);
  await starsApart(reference);
  await tablet(join(outputs, "c.fits"));
  await computer(join(outputs, "b.tif"));

  // The installed app opens the last picture without a network.
  await page.evaluate(() => navigator.serviceWorker.ready);
  await page.close();
  await context.setOffline(true);
  await server.close();
  page = await visit();
  await page.getByText("Continue with last picture").click();
  await page.locator("#name").getByText("d.dng").waitFor();
  await editor(page).idle();
  assert.deepEqual(errors, []);
  console.log("passed");
} finally {
  await context.close();
  await browser.close();
  await server.close().catch(() => {});
}
