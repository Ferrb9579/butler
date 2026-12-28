// Runs as Node inside the checksum-pinned T3 Code v0.1.11 bundle. Drives one
// conversation with the stand-in agent and takes a picture of each state, plus
// the boxes and type of the parts Butler has to match. CI only.
"use strict";

const fs = require("node:fs");
const path = require("node:path");

const [bundle, out, project, gate] = process.argv.slice(2);
const { _electron } = require(path.join(bundle, "resources/app.asar/node_modules/playwright-core"));
const notes = [];

(async () => {
  const env = { ...process.env, STAND_IN_GATE: gate };
  delete env.ELECTRON_RUN_AS_NODE;
  const app = await _electron.launch({
    executablePath: path.join(bundle, "t3code"), env, chromiumSandbox: true, timeout: 30_000,
  });
  const page = await app.firstWindow({ timeout: 30_000 });
  await app.evaluate(({ BrowserWindow }) => {
    const [window] = BrowserWindow.getAllWindows();
    window.setBounds({ x: 0, y: 0, width: 1280, height: 800 });
  });
  const shot = async (name) => {
    await page.waitForTimeout(700);
    await page.screenshot({ path: path.join(out, `t3-${name}.png`) });
    const boxes = await page.evaluate(() => [...document.querySelectorAll(
      "[data-chat-composer-surface],[data-chat-composer-surface] button,[data-timeline-row-kind],[data-timeline-row-id],h1,h2,h3,pre,table",
    )].slice(0, 120).map((node) => {
      const { x, y, width, height } = node.getBoundingClientRect();
      const style = getComputedStyle(node);
      return {
        tag: node.tagName, label: node.getAttribute("aria-label"), kind: node.dataset.timelineRowKind,
        text: node.textContent.slice(0, 60), box: [x, y, width, height].map(Math.round),
        font: `${style.fontSize}/${style.lineHeight} ${style.fontWeight}`, color: style.color,
        background: style.backgroundColor,
      };
    }));
    fs.writeFileSync(path.join(out, `t3-${name}.json`), JSON.stringify(boxes, null, 1));
  };
  const attempt = async (name, run) => {
    try {
      await run();
      notes.push(`ok ${name}`);
      return true;
    } catch (error) {
      notes.push(`failed ${name}: ${String(error).split("\n")[0]}`);
      await shot(`failed-${name.replaceAll(" ", "-")}`).catch(() => {});
      return false;
    }
  };
  const click = (name, options = {}) =>
    page.getByRole(options.role ?? "button", { name }).first().click({ timeout: options.timeout ?? 8_000 });

  try {
    await page.waitForTimeout(6_000);
    await shot("welcome");
    await attempt("leave welcome", async () => {
      const start = page.getByRole("button", { name: /^(Start|Start without an agent|Import threads and start)$/ });
      await start.first().click({ timeout: 15_000 });
    });
    await page.waitForTimeout(2_500);
    await shot("landing");
    await attempt("start without a project", () => click(/Start without a project/));
    await page.waitForTimeout(1_500);
    await shot("new-thread");
    const editor = page.locator("[data-chat-composer-surface] [contenteditable=true]").first();
    await attempt("slash menu", async () => {
      await editor.click({ timeout: 8_000 });
      await page.keyboard.type("/");
      await shot("slash-menu");
      await page.keyboard.press("Backspace");
    });
    await attempt("model picker", async () => {
      await page.locator("[data-chat-composer-surface] button").filter({ hasText: /Opus|Claude|Sonnet|Fable/ })
        .first().click({ timeout: 5_000 });
      await shot("model-picker");
      await page.keyboard.press("Escape");
    });
    await attempt("send", async () => {
      await editor.click();
      await page.keyboard.type("Why does the queue never stop?");
      await shot("typed");
      await page.keyboard.press("Enter");
    });
    await attempt("approval", async () => {
      await page.getByText("rm notes.txt").first().waitFor({ timeout: 25_000 });
      await shot("approval");
    });
    await attempt("approve", () => click(/^Approve/, { timeout: 5_000 }));
    await shot("working");
    fs.writeFileSync(gate, "");
    await attempt("reply", async () => {
      await page.getByText("What changed").first().waitFor({ timeout: 25_000 });
      await page.mouse.move(1270, 60);
      await shot("reply");
    });
    await attempt("reply hovered", async () => {
      await page.getByText("a new test covers").first().hover();
      await shot("reply-hover");
    });
    await attempt("dark", async () => {
      await page.emulateMedia({ colorScheme: "dark" });
      await page.evaluate(() => document.documentElement.classList.add("dark"));
      await shot("reply-dark");
      await page.evaluate(() => document.documentElement.classList.remove("dark"));
      await page.emulateMedia({ colorScheme: "light" });
    });
    for (const section of ["Appearance", "Chat", "Providers", "Threads", "Projects", "Source control & issues", "Worktrees", "Diffs & pull requests"]) {
      await attempt(`settings ${section}`, async () => {
        if (!(await page.getByRole("button", { name: "Back to workspace" }).count())) {
          await page.keyboard.press("Control+Comma");
          await page.waitForTimeout(1_200);
        }
        await page.getByText(section, { exact: true }).first().click({ timeout: 4_000 });
        await shot(`settings-${section.toLowerCase().replace(/[^a-z]+/g, "-")}`);
      });
    }
  } finally {
    fs.writeFileSync(path.join(out, "t3-steps.txt"), `${notes.join("\n")}\n`);
    await app.close().catch(() => {});
  }
})().then(() => process.exit(0), (error) => {
  fs.writeFileSync(path.join(out, "t3-error.txt"), `${String(error).slice(0, 4000)}\n`);
  process.exit(1);
});
