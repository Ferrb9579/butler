"use strict";

// Called only from the pinned native Linux release with its disposable archive
// profile. Record bounded style values and renderer pixels, not page content.
const fs = require("node:fs");

async function readEditorStyles(target, stage) {
  return target.evaluate((element, stage) => {
    const properties = [
      "font-size", "line-height", "font-weight", "color", "background-color",
      "border-top-color", "border-top-width", "border-radius",
      "padding-inline-start", "padding-inline-end", "padding-block-start",
      "padding-block-end", "column-gap", "row-gap", "max-height", "opacity",
    ];
    const slot = (owner, name) => owner?.querySelector('[data-slot="' + name + '"]');
    const sample = (node) => {
      if (!node) return null;
      const { x, y, width, height } = node.getBoundingClientRect();
      if (![x, y, width, height].every(Number.isFinite) || width <= 0 || height <= 0) {
        return null;
      }
      const styles = getComputedStyle(node);
      const css = Object.fromEntries(properties.flatMap((property) => {
        const value = styles.getPropertyValue(property).trim();
        // Only numeric/layout, color and normal CSS keywords can leave
        // the renderer. No font URLs, custom properties, labels or markup.
        if (/^(?:normal|none|auto|transparent|[+\-]?\d+(?:\.\d+)?(?:px|%)?|(?:rgba?|color|oklch|oklab)\([a-z0-9. ,%/+-]+\))$/i.test(value)) {
          return [[property, value]];
        }
        return [];
      }));
      return { rect: [x, y, width, height], css };
    };
    let result;
    if (stage === "draft") {
      if (element.querySelector("h3")?.textContent.trim() !== "New keybinding") return null;
      const trigger = slot(element, "select-trigger");
      const key = element.querySelector("input[data-keybinding-capture]");
      const controls = Array.from(element.querySelectorAll("button"));
      const save = controls.find((button) => button.textContent.trim() === "Save");
      const cancel = controls.find((button) => button.getAttribute("aria-label") === "Cancel new keybinding");
      const when = controls.find((button) => button.getAttribute("aria-label") === "Edit when clause for new keybinding");
      if (!save?.disabled) return null;
      result = {
        row: sample(element), rowLayout: sample(element.firstElementChild),
        title: sample(element.querySelector("h3")),
        command: sample(trigger), chevron: sample(slot(trigger, "select-icon")),
        keyControl: sample(key?.closest('[data-slot="input-control"]')),
        key: sample(key), when: sample(when), save: sample(save), cancel: sample(cancel),
      };
    } else if (stage === "command") {
      const list = slot(element, "select-list");
      const option = slot(list, "select-item");
      result = { popup: sample(element), list: sample(list), firstOption: sample(option) };
    } else {
      return null;
    }
    return Object.values(result).every(Boolean) ? result : null;
  }, stage);
}

// Bounds + offset only: do not serialize labels, controls, or other DOM.
async function readCommandScroll(list) {
  return list.evaluate((node) => {
    const { scrollTop, scrollHeight, clientHeight } = node;
    if (![scrollTop, scrollHeight, clientHeight].every(Number.isFinite) ||
        scrollTop < 0 || clientHeight <= 0 || scrollHeight <= clientHeight) return null;
    const maximum = scrollHeight - clientHeight;
    if (scrollTop > maximum + 1) return null;
    return { offset: scrollTop, maximum, viewport: clientHeight };
  });
}

async function captureCommandScroll(page, popup, prefix) {
  const marker = prefix + "-hover-unverified";
  fs.writeFileSync(marker, "waiting for pinned command list to reach its end\n", { mode: 0o600 });
  const list = popup.locator('[data-slot="select-list"]');
  const arrow = popup.locator('[data-slot="select-scroll-down-arrow"]');
  try {
    await arrow.waitFor({ state: "visible", timeout: 1_000 });
    const before = await readCommandScroll(list);
    const box = await arrow.boundingBox({ timeout: 800 });
    if (!before || before.offset > 1 || !box ||
        ![box.x, box.y, box.width, box.height].every(Number.isFinite) ||
        box.width < 8 || box.height !== 24) return null;
    const x = box.x + box.width / 2;
    const y = box.y + box.height / 2;
    await page.mouse.move(x - 2, y);
    await page.mouse.move(x, y);
    const handle = await page.waitForFunction(() => {
      const nodes = [...document.querySelectorAll('[data-slot="select-popup"] [data-slot="select-list"]')];
      if (nodes.length !== 1) return false;
      const node = nodes[0];
      const maximum = node.scrollHeight - node.clientHeight;
      return maximum > 1 && node.scrollTop >= maximum - 1;
    }, null, { timeout: 6_500 });
    await handle.dispose();
    await arrow.waitFor({ state: "hidden", timeout: 500 });
    const after = await readCommandScroll(list);
    if (!after || after.offset < after.maximum - 1) return null;
    await page.mouse.move(300, 95);
    await page.screenshot({ path: prefix + "-hover-end.png", animations: "disabled", timeout: 1_600 });
    fs.rmSync(marker);
    return { before, after, arrowHeight: box.height };
  } catch {
    return null;
  }
}

async function captureReferenceKeybindingsEditor(page, prefix) {
  const route = page.locator('[data-settings-section="/settings/keybindings"]').filter({ hasText: /^Keybindings$/ });
  const add = page.getByRole("button", { name: "Add keybinding", exact: true });
  const row = page.locator('[data-slot="settings-row"]').filter({
    has: page.getByRole("heading", { name: "New keybinding", exact: true }),
  });
  const command = row.locator('[data-slot="select-trigger"]');
  const popup = page.locator('[data-slot="select-popup"]').filter({
    has: page.locator('[data-slot="select-item"]'),
  });
  let step = "route";
  const status = () => fs.writeFileSync(prefix + "-audit.json", JSON.stringify({ step }) + "\n", { mode: 0o600 });
  status();
  try {
    await route.click({ timeout: 3_000 });
    await page.locator('[data-settings-section="/settings/keybindings"][aria-current="page"]')
      .waitFor({ state: "visible", timeout: 2_000 });
    step = "add";
    status();
    await add.click({ timeout: 3_000 });
    step = "draft";
    status();
    await row.waitFor({ state: "visible", timeout: 2_000 });
    await page.screenshot({ path: prefix + "-draft.png", animations: "disabled", timeout: 2_000 });
    const draft = await readEditorStyles(row, "draft");
    step = draft ? "command" : "draft-geometry";
    status();
    await command.click({ timeout: 2_000 });
    await popup.waitFor({ state: "visible", timeout: 2_000 });
    await page.screenshot({ path: prefix + "-command.png", animations: "disabled", timeout: 2_000 });
    const menu = await readEditorStyles(popup, "command");
    // This optional interaction must not hide a valid original still pair.
    const hover = menu ? await captureCommandScroll(page, popup, prefix) : null;
    step = menu ? "cancel" : "command-geometry";
    status();
    await page.keyboard.press("Escape");
    await popup.waitFor({ state: "hidden", timeout: 2_000 });
    await row.getByRole("button", { name: "Cancel new keybinding", exact: true }).click({ timeout: 2_000 });
    await row.waitFor({ state: "hidden", timeout: 2_000 });
    if (!(draft && menu)) {
      step = !draft ? "draft-geometry" : "command-geometry";
      status();
      return false;
    }
    const target = prefix + "-geometry.json";
    fs.writeFileSync(target + ".tmp", JSON.stringify({ draft, command: menu, ...(hover ? { hover } : {}) }) + "\n", {
      mode: 0o600, flag: "wx",
    });
    fs.renameSync(target + ".tmp", target);
    step = "complete";
    status();
    return true;
  } catch {
    // This probe never chooses a command or clicks Save. Close any transient
    // it opened before handing the fixture back to the separate Archive audit.
    if (await popup.isVisible().catch(() => false)) {
      await page.keyboard.press("Escape").catch(() => {});
    }
    const cancel = row.getByRole("button", { name: "Cancel new keybinding", exact: true });
    if (await cancel.isVisible().catch(() => false)) {
      await cancel.click({ timeout: 800 }).catch(() => {});
    }
    return false;
  }
}

module.exports = { captureReferenceKeybindingsEditor, captureCommandScroll, readEditorStyles, readCommandScroll };
