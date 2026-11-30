// Run as Node using the checksum-pinned T3 binary. Open the disposable fixture
// using its real sidebar route, then keep that Electron window for X11 capture.
// Emit bounded geometry and booleans; only on-screen OCR verifies a frame.
"use strict";

const path = require("node:path");
const fs = require("node:fs");
const { setTimeout: delay } = require("node:timers/promises");
const { captureReferenceKeybindingsEditor } = require("./reference-keybindings-editor.cjs");

// Only these synthetic file states may request renderer measurements. Keep
// all live text, paths, DOM, URLs and environment data out of the artifact.
const FILE_STYLE_STATES = Object.freeze({
  prose: "prose.md",
  nested: "nested-layout.md",
  table: "table-layout.md",
  tableMenu: "table-layout.md",
  code: "inline-style.md",
  alert: "callout-tone.md",
  fileChip: "link-guide.md",
  fileReveal: "search-notes.txt",
  breadcrumbMenu: "project-note.txt",
});

// Geometry only, for exactly the two already verified synthetic review
// fixtures. In particular, do not export code text or repository names.
const REVIEW_STYLE_STATES = Object.freeze({
  committed: Object.freeze({
    scope: "Amber review checkpoint", file: "review-note.txt",
    lines: Object.freeze([
      ["change-deletion", "Vermilion before review"],
      ["change-addition", "Turquoise after review"],
    ]),
  }),
  working: Object.freeze({
    scope: "Uncommitted", file: "working-review.txt",
    lines: Object.freeze([["change-addition", "Golden working draft"]]),
  }),
  scopeMenu: Object.freeze({
    scope: "Changes", menu: Object.freeze(["Changes", "Uncommitted", "Commits"]),
  }),
  commitMenu: Object.freeze({
    scope: "Changes", menu: Object.freeze(["Amber review checkpoint"]),
  }),
});

// Passive, fixture-only telemetry. The OS still sends all input and the
// existing screenshot gates, not this trace, determine native parity.
function installTabDragTrace({ width, height }) {
  if (innerWidth !== width || innerHeight !== height) return null;
  const samples = [];
  const started = performance.now();
  const read = () => {
    const tabs = [...document.querySelectorAll("div[data-active-tab]")]
      .filter((node) => {
        const rect = node.getBoundingClientRect();
        return rect.y >= 0 && rect.y < 34 && rect.x > 690 && rect.width > 10;
      })
      .map((node) => {
        const label = node.querySelector("button span.truncate")?.textContent.trim();
        const kind = label === "project-note.txt" ? "file" : label === "Files" ? "files" : null;
        if (kind === null) return null;
        const style = getComputedStyle(node);
        const { x, width: tabWidth } = node.getBoundingClientRect();
        return {
          kind, x: Math.round(x * 10) / 10, width: Math.round(tabWidth * 10) / 10,
          active: node.dataset.activeTab === "true",
          lifted: style.zIndex === "10", transformed: style.transform !== "none",
        };
      }).filter(Boolean);
    return tabs.length === 2 && tabs[0].kind !== tabs[1].kind ? tabs : null;
  };
  let seq = 0;
  let tracking = false;
  function sample(phase, eventId) {
    if (samples.length >= 80) return;
    const tabs = read();
    if (tabs) samples.push({ phase, eventId, ms: Math.round(performance.now() - started), tabs });
  }
  function event(e) {
    if (!e.isTrusted || (e.type === "keydown" ? e.key !== "Escape" : e.button !== 0)) return;
    if (e.type === "pointerdown") {
      const tab = e.target instanceof Element && e.target.closest("div[data-active-tab]");
      tracking = Boolean(tab && read());
    }
    if (!tracking) return;
    const eventId = ++seq;
    const phase = e.type === "keydown" ? "escape" : e.type;
    sample(phase, eventId);
    if (phase === "escape" || phase === "pointerup") {
      requestAnimationFrame(() => sample(phase + "-frame", eventId));
      setTimeout(() => sample(phase + "-settled", eventId), 300);
    }
    if (phase === "pointerup") tracking = false;
  }
  for (const type of ["keydown", "pointerdown", "pointerup"]) {
    window.addEventListener(type, event, { capture: true, passive: true });
  }
  return samples;
}

async function readReviewStyles(page, kind) {
  if (!Object.hasOwn(REVIEW_STYLE_STATES, kind)) return null;
  return page.evaluate(({ scope, file, lines, menu }) => {
    const selector = '[aria-label="Diff scope: ' + scope + '"]';
    const trigger = [...document.querySelectorAll(selector)]
      .find((node) => node.textContent.trim() === scope);
    if (!trigger || innerWidth !== 1280 || innerHeight !== 800) return null;
    const props = [
      "color", "background-color", "font-family", "font-size", "font-weight",
      "line-height", "letter-spacing", "padding", "margin", "gap", "width",
      "height", "border-radius", "border-width", "opacity", "tab-size",
    ];
    const atoms = new Set([
      "color", "background-color", "opacity", "font-size", "font-family",
      "font-weight", "line-height", "letter-spacing", "tab-size",
    ]);
    const sample = (node) => {
      if (!node) return null;
      const box = node.getBoundingClientRect();
      if (![box.x, box.y, box.width, box.height].every(Number.isFinite) ||
          box.width <= 0 || box.height <= 0 || box.x >= innerWidth || box.y >= innerHeight ||
          box.x + box.width <= 0 || box.y + box.height <= 0) return null;
      const style = getComputedStyle(node);
      const css = Object.fromEntries(props.flatMap((key) => {
        const value = style.getPropertyValue(key).trim();
        // No url(), files, custom ids, newlines or unbounded CSS values.
        const safe = value.length <= 160 && /^[#a-zA-Z0-9 .,%()"'-]+$/.test(value) &&
          !value.toLowerCase().includes("url(");
        return safe ? [[key, value]] : [];
      }));
      return {
        rect: [box.x, box.y, box.width, box.height].map((n) => Number(n.toFixed(3))),
        css,
      };
    };
    const compactStyle = (node) => {
      const result = sample(node);
      return result && {
        rect: result.rect,
        css: Object.fromEntries(Object.entries(result.css).filter(([key]) => atoms.has(key))),
      };
    };
    const triggerStyle = sample(trigger);
    if (!triggerStyle || triggerStyle.rect[0] < 700 || triggerStyle.rect[1] >= 70) return null;
    if (menu) {
      const selector = '[data-slot="menu-radio-item"], [data-slot="menu-sub-trigger"]';
      for (const popup of [...document.querySelectorAll('[data-slot="menu-popup"]')].slice(0, 8)) {
        const candidates = [...popup.querySelectorAll(selector)].slice(0, 24);
        const items = menu.map((label) => candidates.find((node) =>
          node.textContent.trim() === label ||
          [...node.querySelectorAll("span")].slice(0, 12).some((child) => child.textContent.trim() === label)));
        const rect = sample(popup);
        if (!rect || !items.every((item) => sample(item))) continue;
        return { scopeTrigger: triggerStyle, popup: rect, rows: items.map(sample) };
      }
      return null;
    }
    const hosts = [...document.querySelectorAll(".diff-render-surface diffs-container")].slice(0, 24);
    for (const host of hosts) {
      const root = host.shadowRoot ?? host;
      const title = root.querySelector("[data-title]");
      const header = root.querySelector("[data-diffs-header]");
      if (title?.textContent.trim() !== file || !sample(header)) continue;
      const rowStyles = [];
      for (const [change, text] of lines) {
        const candidates = [...root.querySelectorAll('[data-line][data-line-type="' + change + '"]')];
        const row = candidates.find((node) => node.textContent.trim() === text && sample(node));
        if (!row) break;
        const column = [...root.querySelectorAll('[data-column-number][data-line-type="' + change + '"]')]
          .map(sample).find((item) => item && Math.abs(item.rect[1] - row.getBoundingClientRect().y) <= 1);
        const highlights = [...row.querySelectorAll("[data-diff-span]")];
        rowStyles.push({
          body: sample(row), gutter: column ?? null,
          highlightCount: highlights.length,
          highlights: highlights.slice(0, 8).map(compactStyle).filter(Boolean),
          firstToken: compactStyle(row.querySelector("span")),
        });
      }
      if (rowStyles.length === lines.length) {
        return { scopeTrigger: triggerStyle, host: sample(host), header: sample(header),
          rows: rowStyles, separator: sample(root.querySelector("[data-separator]")) };
      }
    }
    return null;
  }, REVIEW_STYLE_STATES[kind]);
}

async function readFileStyles(page, kind, filename) {
  if (!Object.hasOwn(FILE_STYLE_STATES, kind) || FILE_STYLE_STATES[kind] !== filename) return null;
  return page.evaluate(({ kind, filename }) => {
    const crumb = [...document.querySelectorAll('[data-current-file-crumb="true"]')]
      .find((candidate) => candidate.textContent.trim() === filename);
    if (!crumb) return null;
    const pane = crumb.closest("[data-preview-panel-mode]");
    if (!pane) return null;
    const markup = pane.querySelector(".chat-markdown");
    const rectOf = (node) => {
      const rect = node.getBoundingClientRect();
      return Object.fromEntries(["x", "y", "width", "height"].map((key) => [
        key, Number(rect[key].toFixed(3)),
      ]));
    };
    const sample = (node, extras = []) => {
      if (!node) return null;
      const rect = rectOf(node);
      if (rect.width <= 0 || rect.height <= 0) return null;
      const css = getComputedStyle(node);
      const fields = [
        "display", "box-sizing", "color", "background-color",
        "font-family", "font-size", "font-weight", "font-style", "line-height",
        "letter-spacing", "vertical-align", "text-align", "white-space",
        "column-gap", "row-gap", "overflow-x", "overflow-y", "opacity",
        "width", "height", "min-width", "max-width", "margin", "padding",
        "border-top", "border-right", "border-bottom", "border-left",
        "border-radius", "box-shadow", "backdrop-filter", "text-decoration-line",
        "text-underline-offset", ...extras,
      ];
      return { rect, css: Object.fromEntries(fields.map((key) => [
        key, css.getPropertyValue(key).trim().slice(0, 256),
      ])) };
    };
    const one = (base, selector) => base?.querySelector(selector) ?? null;
    const table = one(markup, "table");
    const alert = one(markup, '[data-markdown-alert="note"]');
    const warning = one(markup, '[data-markdown-alert="warning"]');
    const link = one(markup, ".chat-markdown-file-link");
    const popup = [...document.querySelectorAll('[data-slot="menu-popup"]')]
      .find((candidate) => candidate.textContent.includes("Copy as Markdown"));
    const crumbBrowse = one(pane, 'button[aria-label="Browse src"]');
    const breadcrumbMenu = kind === "breadcrumbMenu" && crumbBrowse
      ? [...document.querySelectorAll('[data-slot="menu-popup"]')].map((menu) => ({
          menu,
          folder: one(menu, '[data-slot="menu-item"]'),
          selected: one(menu, '[data-slot="menu-radio-item"][aria-current="page"]'),
        })).find(({ folder, selected }) =>
          folder?.textContent.trim() === "examples" && selected?.textContent.trim() === filename)
      : null;
    const editor = pane.querySelector("diffs-container");
    const editorRoot = editor?.shadowRoot ?? editor;
    const line = one(editorRoot, '[data-file-link-reveal][data-line="64"]');
    const gutter = one(editorRoot, '[data-file-link-reveal][data-column-number="64"]') ??
      one(editorRoot, "[data-file-link-reveal][data-column-number]");
    const byKind = {
      prose: () => markup && { root: sample(markup), heading: sample(one(markup, "h1")), paragraph: sample(one(markup, "p")) },
      nested: () => one(markup, "ol ol ol") && {
        outer: sample(one(markup, "ol")), item: sample(one(markup, "li")),
        inner: sample(one(markup, "ol ol")), leaf: sample(one(markup, "ol ol ol")),
        checkbox: sample(one(markup, 'input[type="checkbox"]')),
      },
      table: () => table && {
        root: sample(table), wrapper: sample(one(markup, ".chat-markdown-table-container")),
        header: sample(one(table, "th")), cell: sample(one(table, "td")),
        copyButton: sample(one(markup, 'button[aria-label="Copy table"]')),
      },
      tableMenu: () => popup && {
        popup: sample(popup), option: sample(one(popup, '[role="menuitem"]')),
      },
      code: () => one(markup, "code") && {
        paragraph: sample(one(markup, "p")), code: sample(one(markup, "code"), ["box-decoration-break"]),
      },
      alert: () => alert && warning && {
        note: sample(alert), noteTitle: sample(one(alert, "[data-markdown-alert-label]")),
        warning: sample(warning), warningTitle: sample(one(warning, "[data-markdown-alert-label]")),
      },
      fileChip: () => link && {
        paragraph: sample(one(markup, "p")), chip: sample(link, ["--context-chip-ink"]),
        icon: sample(one(link, "svg")), label: sample(one(link, '[data-slot="context-chip-label"]')),
      },
      breadcrumbMenu: () => breadcrumbMenu && {
        toolbar: sample(one(pane, "[data-surface-subheader]")),
        breadcrumbs: sample(one(pane, "[data-file-breadcrumbs]")),
        activeCrumb: sample(one(crumb, '[aria-current="page"] span')),
        trigger: sample(crumbBrowse),
        popup: sample(breadcrumbMenu.menu),
        firstFolder: sample(breadcrumbMenu.folder),
        firstFolderIcon: sample(one(breadcrumbMenu.folder, "svg")),
        checkedFile: sample(breadcrumbMenu.selected),
        checkedFileIcon: sample(one(breadcrumbMenu.selected, "svg")),
      },
      fileReveal: () => line && {
        editor: sample(editor, ["--diffs-bg", "--diffs-font-family"]),
        line: sample(line, ["--diffs-line-bg"]),
        gutter: sample(gutter, ["--diffs-selection-number-fg"]),
        breadcrumbs: sample(one(pane, "[data-file-breadcrumbs]")),
        activeCrumb: sample(one(crumb, '[aria-current="page"] span')),
      },
    };
    const result = byKind[kind]();
    const required = {
      prose: ["root", "heading", "paragraph"],
      nested: ["outer", "item", "inner", "leaf", "checkbox"],
      table: ["root", "wrapper", "header", "cell"],
      tableMenu: ["popup", "option"],
      code: ["paragraph", "code"],
      alert: ["note", "noteTitle", "warning", "warningTitle"],
      fileChip: ["paragraph", "chip", "icon", "label"],
      fileReveal: ["editor", "line"],
      breadcrumbMenu: ["toolbar", "trigger", "popup", "firstFolder", "checkedFile"],
    };
    return result && required[kind].every((key) => result[key]) ? result : null;
  }, { kind, filename });
}

// This runs only against the checksum-verified disposable Archive database.
// Do not log any text, attributes, HTML, selectors from user inputs or paths.
async function readArchiveConfirmationGeometry(modal) {
  return modal.evaluate((element) => {
    const properties = [
      "box-sizing", "line-height", "font-size", "border-top-width",
      "padding-top", "padding-bottom", "background-color", "box-shadow",
    ];
    const sample = (node) => {
      if (!node) return null;
      const box = node.getBoundingClientRect();
      const coordinates = [box.x, box.y, box.width, box.height];
      if (!coordinates.every(Number.isFinite) || box.width <= 0 || box.height <= 0) return null;
      const style = getComputedStyle(node);
      return {
        rect: coordinates,
        style: Object.fromEntries(properties.map((name) => [name, style.getPropertyValue(name)])),
      };
    };
    const item = (slot) => element.querySelector('[data-slot="' + slot + '"]');
    const footer = item("alert-dialog-footer");
    const buttons = Array.from(footer?.querySelectorAll("button") ?? []);
    const measurement = {
      popup: sample(element),
      header: sample(item("alert-dialog-header")),
      title: sample(item("alert-dialog-title")),
      description: sample(item("alert-dialog-description")),
      footer: sample(footer),
      // The source's desktop DOM order is Cancel, then Confirm.
      cancel: sample(buttons[0]),
      confirm: sample(buttons[1]),
    };
    return Object.values(measurement).every(Boolean) && buttons.length === 2 ? measurement : null;
  });
}

async function readArchiveConfirmationFocus(page, onGeometry) {
  const row = page.getByText("Release launch check", { exact: true });
  const remove = page.getByRole("button", { name: "Delete Release launch check", exact: true });
  const modal = page.getByRole("alertdialog", {
    name: 'Delete thread "Release launch check"?',
    exact: true,
  });
  try {
    await row.waitFor({ state: "visible", timeout: 2_000 });
    await remove.click({ timeout: 2_000 });
    await modal.waitFor({ state: "visible", timeout: 2_000 });
    const cancel = modal.getByRole("button", { name: "Cancel", exact: true });
    const confirm = modal.getByRole("button", { name: "Confirm", exact: true });
    const focused = (locator) => locator.evaluate((element) => element === document.activeElement);
    const focusedAfterMount = await cancel.evaluate((element) => new Promise((resolve) => {
      // Wait for the same Base UI focus microtasks as an actual rendered dialog.
      requestAnimationFrame(() => requestAnimationFrame(() => resolve(element === document.activeElement)));
    }));
    if (onGeometry) {
      // Avoid comparing the early scaled popup to the settled native frame.
      // A missing geometry sample must never invalidate the focus proof.
      await modal.evaluate((element) => Promise.race([
        Promise.allSettled(element.getAnimations().map((animation) => animation.finished)),
        new Promise((resolve) => setTimeout(resolve, 450)),
      ])).catch(() => {});
      const geometry = await readArchiveConfirmationGeometry(modal).catch(() => null);
      if (geometry) onGeometry(geometry);
    }
    await page.keyboard.press("Tab");
    const tabReachedConfirm = await focused(confirm);
    await page.keyboard.press("Shift+Tab");
    const reverseTabReachedCancel = await focused(cancel);
    await page.keyboard.press("Escape");
    await modal.waitFor({ state: "hidden", timeout: 2_000 });
    const archivedRowPreserved = await row.isVisible() && await remove.isVisible();
    const focusRestoredToDelete = await focused(remove);
    return { focusedAfterMount, tabReachedConfirm, reverseTabReachedCancel,
      archivedRowPreserved, focusRestoredToDelete };
  } catch {
    // Never activate Confirm, even in a failed diagnostic.
    if (await modal.isVisible().catch(() => false)) await page.keyboard.press("Escape").catch(() => {});
    return { incomplete: true };
  }
}

async function main() {
  let app;
  const stop = new AbortController();
  const onStop = () => stop.abort();
  process.once("SIGTERM", onStop);
  process.once("SIGINT", onStop);
  const ready = process.argv[4];
  const size = { width: Number(process.argv[5]), height: Number(process.argv[6]) };
  const diagnosticPng = process.argv[7];
  const markdown = process.argv[8] === "--markdown-fixture";
  const fileStyles = process.argv[8] === "--file-preview-styles";
  const archive = process.argv[8] === "--archive-panel";
  const tabDragTrace = process.argv[8] === "--tab-drag-trace";
  const branch = markdown || fileStyles || archive || tabDragTrace ? undefined : process.argv[8];
  const failures = { page: 0, console: 0 };
  const report = (summary) => fs.writeFileSync(process.argv[3], JSON.stringify(summary) + "\n", {
    mode: 0o600,
  });
  let stage = "start";
  try {
    const bundle = path.resolve(process.argv[2]);
    const { _electron } = require(path.join(
      bundle, "resources/app.asar/node_modules/playwright-core",
    ));
    const env = { ...process.env };
    delete env.ELECTRON_RUN_AS_NODE;
    delete env.DEBUG;
    delete env.PWDEBUG;
    stage = "launch";
    app = await _electron.launch({
      executablePath: path.join(bundle, "t3code"),
      env,
      chromiumSandbox: true,
      timeout: 15_000,
    });
    stage = "window";
    const page = await app.firstWindow({ timeout: 10_000 });
    page.on("pageerror", () => failures.page++);
    page.on("console", (message) => {
      if (message.type() === "error") failures.console++;
    });
    stage = "native-window";
    const native = await app.browserWindow(page);
    const xid = await native.evaluate((window, size) => {
      // The pinned Linux reference is x86-64. An X11 resource ID fits in
      // the low 32 bits of the native unsigned-long handle.
      const handle = window.getNativeWindowHandle();
      if (handle.length < 4) return 0;
      window.setBounds({ x: 0, y: 0, ...size });
      return handle.readUInt32LE(0);
    }, size);
    if (!Number.isSafeInteger(xid) || xid <= 0) throw new Error("Invalid Electron XID");
    // Size before navigation; a native resize after the selected view has
    // rendered may rebuild the virtual timeline.
    stage = "viewport-size";
    await page.waitForFunction(
      ({ width, height }) => innerWidth === width && innerHeight === height,
      size, { timeout: 8_000 },
    );

    if (archive) {
      stage = "archive-settings-ready";
      if (ready === undefined) throw new Error("Native Archive readiness file is required");
      const archivedRow = page.locator("li[data-thread-item]", { hasText: "Release launch check" });
      await page.getByRole("button", { name: "Settings", exact: true }).click({ timeout: 12_000 });
      const archiveLink = page.getByText("Archive", { exact: true });
      await archiveLink.first().waitFor({ state: "attached", timeout: 8_000 });
      if (await archivedRow.count()) throw new Error("Archive seed unexpectedly appeared in active history");
      const pid = app.process().pid;
      if (!Number.isSafeInteger(pid) || pid <= 0) throw new Error("Invalid Electron PID");
      report({ stage, fixtureOnly: true, nativeSize: size, failures });
      fs.writeFileSync(`${ready}.tmp`, `${pid} ${xid}\n`, { mode: 0o600, flag: "wx" });
      fs.renameSync(`${ready}.tmp`, ready);
      app.once("close", onStop);
      const expires = Date.now() + 90_000;
      let focusProbed = false;
      let keybindingsProbed = false;
      while (!stop.signal.aborted && Date.now() < expires) {
        if (!focusProbed && fs.existsSync(`${ready}.archive-confirmation-focus`)) {
          focusProbed = true;
          let geometry;
          const focus = await readArchiveConfirmationFocus(page, (sample) => { geometry = sample; });
          const target = process.argv[3].replace(/renderer-diagnostic\.json$/, "confirmation-focus.json");
          if (target === process.argv[3]) throw new Error("Archive focus proof requires a dedicated filename");
          fs.writeFileSync(`${target}.tmp`, JSON.stringify(focus) + "\n", { mode: 0o600, flag: "wx" });
          fs.renameSync(`${target}.tmp`, target);
          if (geometry && !focus.incomplete) {
            const format = target.replace(/confirmation-focus\.json$/, "confirmation-geometry.json");
            const temporary = format + ".tmp";
            try {
              fs.writeFileSync(temporary, JSON.stringify(geometry) + "\n", { mode: 0o600, flag: "wx" });
              fs.renameSync(temporary, format);
            } catch {}
          }
        }
        if (!keybindingsProbed && fs.existsSync(`${ready}.keybindings-editor`)) {
          keybindingsProbed = true;
          const prefix = path.join(path.dirname(process.argv[3]), "t3-keybindings-editor");
          await captureReferenceKeybindingsEditor(page, prefix);
        }
        await delay(150);
      }
      return;
    }

    stage = "thread";
    const thread = page.locator("li[data-thread-item]", { hasText: "Release launch check" });
    await thread.click({ timeout: 12_000 });
    stage = "transcript";
    const user = "Does the release open?";
    const assistant = markdown ? "Lead line continues here." : "The release opens and shows this thread.";
    const timeline = page.locator('[data-timeline-row-kind="message"]');
    await Promise.all([user, assistant].map((phrase) =>
      timeline.getByText(phrase, { exact: true })
        .waitFor({ state: "visible", timeout: 10_000 })
        .catch(() => {}),
    ));
    const readTranscript = () => page.evaluate(({ user, assistant }) => {
      const rows = [...document.querySelectorAll('[data-timeline-row-kind="message"]')];
      const geometry = (rect) => rect ? {
        x: Math.round(rect.x), y: Math.round(rect.y),
        width: Math.round(rect.width), height: Math.round(rect.height),
      } : null;
      const count = (id, phrase) => {
        const row = rows.find((element) => element.dataset.messageId === id);
        if (!row) return {
          row: false, phrase: false, intersectsViewport: false, rect: null,
          textRect: null, textTopHits: 0,
        };
        const rect = row.getBoundingClientRect();
        const viewport = row.closest(".messages-timeline-scroll")?.getBoundingClientRect();
        // Sample the actual phrase rather than the much larger timeline row.
        // Both fixture messages are plain single text nodes in the Find body.
        let textRect = null;
        let textTopHits = 0;
        const body = row.querySelector("[data-thread-find-text]");
        if (body) {
          const walker = document.createTreeWalker(body, NodeFilter.SHOW_TEXT);
          for (let node; (node = walker.nextNode());) {
            const start = node.textContent.indexOf(phrase);
            if (start < 0) continue;
            const range = document.createRange();
            range.setStart(node, start);
            range.setEnd(node, start + phrase.length);
            const phraseRect = range.getClientRects()[0];
            if (!phraseRect || phraseRect.width <= 0 || phraseRect.height <= 0) continue;
            textRect = geometry(phraseRect);
            const y = phraseRect.top + phraseRect.height * 0.25;
            textTopHits = [0.2, 0.5, 0.8].filter((fraction) => {
              const x = phraseRect.left + phraseRect.width * fraction;
              return row.contains(document.elementFromPoint(x, y));
            }).length;
            break;
          }
        }
        return {
          row: true,
          phrase: row.innerText.includes(phrase),
          rect: geometry(rect),
          textRect,
          textTopHits,
          intersectsViewport:
            rect.width > 0 && rect.height > 0 &&
            rect.right > Math.max(0, viewport?.left ?? 0) &&
            rect.bottom > Math.max(0, viewport?.top ?? 0) &&
            rect.left < Math.min(innerWidth, viewport?.right ?? innerWidth) &&
            rect.top < Math.min(innerHeight, viewport?.bottom ?? innerHeight),
        };
      };
      return {
        viewport: { width: innerWidth, height: innerHeight },
        timeline: geometry(document.querySelector(".messages-timeline-scroll")?.getBoundingClientRect()),
        loading: document.querySelectorAll('[data-timeline-loading="true"]').length,
        rows: rows.length,
        user: count("launch-check-user", user),
        assistant: count("launch-check-assistant", assistant),
      };
    }, { user, assistant });
    stage = "provider-status-dismiss";
    const status = page.locator('.chat-banner-lane [role="alert"]').filter({
      has: page.getByText("Codex provider status", { exact: true }),
    });
    await status.waitFor({ state: "visible", timeout: 4_000 }).catch(() => {});
    let bannerDismissed = false;
    let beforeDismiss = null;
    if (await status.isVisible()) {
      const { user, assistant } = await readTranscript();
      beforeDismiss = { user, assistant };
      // This is the app's normal, non-persistent dismissal in this
      // disposable profile. Never touch its provider settings or Refresh.
      await status.getByRole("button", { name: "Dismiss Codex provider error", exact: true })
        .click({ timeout: 4_000 });
      await status.waitFor({ state: "hidden", timeout: 4_000 });
      bannerDismissed = true;
    }
    const summary = await readTranscript();
    let markdownParagraphs = null;
    if (markdown) {
      markdownParagraphs = await page.evaluate(() => {
        const body = document.querySelector(
          '[data-message-id="launch-check-assistant"] [data-thread-find-text]',
        );
        const paragraphs = [...(body?.querySelectorAll("p") ?? [])];
        return {
          count: paragraphs.length,
          first: paragraphs[0]?.innerText === "Lead line continues here.",
          second: paragraphs[1]?.innerText === "Second paragraph stands apart.",
          // Additional diagnostics only. Both paragraphs and their spacing
          // must independently pass the real X11 image checks in Bash.
          gap: paragraphs.length === 2 ? Math.round(
            paragraphs[1].getBoundingClientRect().top - paragraphs[0].getBoundingClientRect().bottom,
          ) : null,
        };
      }).catch(() => null);
    }
    let compactHeader = null;
    if (size.width === 1000) {
      stage = "compact-header";
      const toggle = page.getByRole("button", { name: "Toggle thread details panel", exact: true });
      await toggle.waitFor({ state: "visible", timeout: 5_000 });
      compactHeader = {
        toggle: await toggle.isVisible(),
        inline: await page.locator('[data-thread-details-panel="inline"]:visible').count(),
        popover: await page.locator('[data-thread-details-panel="popover"]:visible').count(),
      };
      // The compact native flow must start without a card and use the
      // scoped app control. The real open/dismissal evidence stays in X11.
      if (!compactHeader.toggle || compactHeader.inline !== 0 || compactHeader.popover !== 0) {
        report({ stage, failures, compactHeader, incomplete: true });
        process.exitCode = 1;
        return;
      }
    }
    if (branch !== undefined) {
      stage = "branch-inline";
      if (size.width !== 1280 || !/^[a-z]{3,24}$/.test(branch)) {
        throw new Error("Invalid branch diagnostic fixture");
      }
      // Wait for the actual local Git status to paint in T3's inline details
      // card. Do not click the selector. DOM is readiness only; native OCR
      // on the same XID is still required before the pair can pass.
      await page.locator('[data-thread-details-panel="inline"]')
        .getByLabel(`Branch: ${branch}`, { exact: true })
        .waitFor({ state: "visible", timeout: 12_000 });
    }
    const nativeSize = await native.evaluate((window) => {
      const { width, height } = window.getBounds();
      return { width, height };
    });
    const result = {
      stage: "complete", failures, nativeSize, bannerDismissed, beforeDismiss, ...summary,
      ...(compactHeader === null ? {} : { compactHeader }),
      ...(branch === undefined ? {} : { branchInline: true }),
      ...(markdown ? { markdownParagraphs } : {}),
    };
    report(result);
    if (ready !== undefined) {
      if (nativeSize.width !== size.width || nativeSize.height !== size.height ||
          summary.viewport.width !== size.width || summary.viewport.height !== size.height ||
          !summary.user.phrase || !summary.user.intersectsViewport ||
          !summary.assistant.phrase || !summary.assistant.intersectsViewport) {
        process.exitCode = 1;
        return;
      }
      const pid = app.process().pid;
      if (!Number.isSafeInteger(pid) || pid <= 0) throw new Error("Invalid Electron PID");
      // This private file tells bash which real window to capture, never how
      // to evaluate a frame. Rename so bash only sees a complete PID and XID.
      fs.writeFileSync(`${ready}.tmp`, `${pid} ${xid}\n`, { mode: 0o600, flag: "wx" });
      fs.renameSync(`${ready}.tmp`, ready);
      app.once("close", onStop);
      const expires = Date.now() + 155_000;
      let diagnosed = false;
      const fileStyleResults = {};
      const processedStyles = new Set();
      const reviewStyleResults = {};
      const processedReviewStyles = new Set();
      let lastTabDragTrace = "";
      let tabDragSamples;
      let lastNativeEscapeTrace = "";
      let nativeEscapeSamples;
      if (tabDragTrace) {
        try {
          nativeEscapeSamples = await native.evaluateHandle((window) => {
            const observed = [];
            const start = Date.now();
            window.webContents.on("before-input-event", (_event, input) => {
              if (observed.length >= 32 || input.key !== "Escape" ||
                  !["keyUp", "keyDown", "rawKeyDown"].includes(input.type)) return;
              observed.push({ type: input.type, atMs: Date.now() - start, focused: window.isFocused(),
                repeated: input.isAutoRepeat === true });
            });
            return observed;
          });
        } catch {}
      }
      if (tabDragTrace) {
        try {
          // Retain this handle in the Playwright host rather than attaching
          // inspection state to window or intercepting upstream events.
          tabDragSamples = await page.evaluateHandle(installTabDragTrace, size);
        } catch {}
      }
      while (!stop.signal.aborted && Date.now() < expires) {
        if (nativeEscapeSamples) {
          try {
            const observed = await nativeEscapeSamples.jsonValue();
            const serialized = JSON.stringify(observed);
            if (Array.isArray(observed) && serialized !== lastNativeEscapeTrace) {
              const target = process.argv[3].replace(/renderer-diagnostic\.json$/, "tab-drag-native-escape.json");
              fs.writeFileSync(`${target}.tmp`, serialized + "\n", { mode: 0o600 });
              fs.renameSync(`${target}.tmp`, target);
              lastNativeEscapeTrace = serialized;
            }
          } catch {}
        }
        if (tabDragSamples) {
          try {
            const observed = await tabDragSamples.jsonValue();
            const serialized = JSON.stringify(observed);
            if (observed?.length && serialized !== lastTabDragTrace) {
              const target = process.argv[3].replace(/renderer-diagnostic\.json$/, "tab-drag-trace.json");
              fs.writeFileSync(`${target}.tmp`, serialized + "\n", { mode: 0o600 });
              fs.renameSync(`${target}.tmp`, target);
              lastTabDragTrace = serialized;
            }
          } catch {}
        }
        if (branch !== undefined) {
          for (const kind of Object.keys(REVIEW_STYLE_STATES)) {
            const request = `${ready}.review-style-${kind}`;
            if (processedReviewStyles.has(kind) || !fs.existsSync(request)) continue;
            try {
              const result = await readReviewStyles(page, kind);
              if (!result || !fs.existsSync(request)) continue;
              reviewStyleResults[kind] = result;
              const target = process.argv[3].replace(/renderer-diagnostic\.json$/, "review-style-audit.json");
              fs.writeFileSync(`${target}.tmp`, JSON.stringify(reviewStyleResults, null, 2) + "\n", { mode: 0o600 });
              fs.renameSync(`${target}.tmp`, target);
              processedReviewStyles.add(kind);
              fs.writeFileSync(`${request}.done`, "", { mode: 0o600, flag: "wx" });
            } catch {}
          }
        }
        if (fileStyles) {
          for (const [kind, filename] of Object.entries(FILE_STYLE_STATES)) {
            const request = `${ready}.style-${kind}`;
            if (processedStyles.has(kind) || !fs.existsSync(request)) continue;
            try {
              const result = await readFileStyles(page, kind, filename);
              if (!result || !fs.existsSync(request)) continue;
              fileStyleResults[kind] = result;
              const target = process.argv[3].replace(/renderer-diagnostic\.json$/, "style-audit.json");
              fs.writeFileSync(`${target}.tmp`, JSON.stringify(fileStyleResults, null, 2) + "\n", { mode: 0o600 });
              fs.renameSync(`${target}.tmp`, target);
              processedStyles.add(kind);
              fs.writeFileSync(`${request}.done`, "", { mode: 0o600, flag: "wx" });
            } catch {}
          }
        }
        if (!diagnosed && diagnosticPng && fs.existsSync(`${ready}.diagnostic`)) {
          diagnosed = true;
          // Triggered only if the physical transcript is blank. Capture the
          // same-size renderer separately, never as a native pair candidate.
          let screenshot = "failed";
          try {
            if (await page.evaluate(
              ({ width, height }) => innerWidth === width && innerHeight === height &&
                document.querySelector("[data-chat-header]")?.innerText.includes("Release launch check"),
              size,
            )) {
              await page.screenshot({ path: diagnosticPng, scale: "css", timeout: 5_000 });
              screenshot = "captured";
            }
          } catch {}
          report({ ...result, rendererDiagnostic: screenshot });
          fs.writeFileSync(`${ready}.diagnosed`, "", { mode: 0o600, flag: "wx" });
        }
        await delay(250, undefined, { signal: stop.signal, ref: false }).catch(() => {});
      }
    }
  } catch {
    // Never include Playwright errors, logs, HTML or URLs in the artifact.
    report({ stage, failures, incomplete: true });
    process.exitCode = 1;
  } finally {
    if (app) {
      const child = app.process();
      await Promise.race([app.close().catch(() => {}), delay(2_000, undefined, { ref: false })]);
      if (child.exitCode === null && child.signalCode === null) child.kill("SIGKILL");
    }
    process.off("SIGTERM", onStop);
    process.off("SIGINT", onStop);
  }
}

if (require.main === module) void main();
module.exports = { FILE_STYLE_STATES, readArchiveConfirmationFocus, readArchiveConfirmationGeometry, readFileStyles, readReviewStyles };
