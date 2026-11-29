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

async function captureReferenceKeybindingsEditor(page, prefix) {
  const route = page.locator('a[href$="/settings/keybindings"]').filter({ hasText: /^Keybindings$/ });
  const add = page.getByRole("button", { name: "Add keybinding", exact: true });
  const row = page.locator('[data-slot="settings-row"]').filter({
    has: page.getByRole("heading", { name: "New keybinding", exact: true }),
  });
  const command = row.locator('[data-slot="select-trigger"]');
  const popup = page.locator('[data-slot="select-popup"]').filter({
    has: page.locator('[data-slot="select-item"]'),
  });
  try {
    await route.click({ timeout: 2_000 });
    await add.click({ timeout: 2_000 });
    await row.waitFor({ state: "visible", timeout: 2_000 });
    const draft = await readEditorStyles(row, "draft");
    if (!draft) return false;
    await page.screenshot({ path: prefix + "-draft.png", animations: "disabled", timeout: 2_000 });
    await command.click({ timeout: 2_000 });
    await popup.waitFor({ state: "visible", timeout: 2_000 });
    await page.screenshot({ path: prefix + "-command.png", animations: "disabled", timeout: 2_000 });
    const menu = await readEditorStyles(popup, "command");
    if (!menu) return false;
    await page.keyboard.press("Escape");
    await popup.waitFor({ state: "hidden", timeout: 2_000 });
    await row.getByRole("button", { name: "Cancel new keybinding", exact: true }).click({ timeout: 2_000 });
    await row.waitFor({ state: "hidden", timeout: 2_000 });
    const target = prefix + "-geometry.json";
    fs.writeFileSync(target + ".tmp", JSON.stringify({ draft, command: menu }) + "\n", {
      mode: 0o600, flag: "wx",
    });
    fs.renameSync(target + ".tmp", target);
    return true;
  } catch {
    // This probe never chooses a command or clicks Save.
    return false;
  }
}

module.exports = { captureReferenceKeybindingsEditor, readEditorStyles };
