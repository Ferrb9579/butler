"use strict";

const assert = require("node:assert/strict");
const test = require("node:test");
const { FILE_STYLE_STATES, readArchiveConfirmationFocus, readArchiveConfirmationGeometry, readFileStyles, readReviewStyles } = require("./diagnose-reference-find.cjs");

function element(style = {}, children = {}) {
  return {
    textContent: "unrelated synthetic text that must not be emitted",
    outerHTML: "<ignored-private-field>",
    style,
    getBoundingClientRect: () => ({ x: 13.125, y: 24.25, width: 160, height: 66 }),
    querySelector: (selector) => children[selector] ?? null,
  };
}

function localPage(filename, pane, menus = []) {
  const crumb = {
    textContent: filename,
    querySelector: () => null,
    closest: (selector) => selector === "[data-preview-panel-mode]" ? pane : null,
  };
  return {
    evaluate(callback, args) {
      const previousDocument = global.document;
      const previousStyle = global.getComputedStyle;
      global.document = {
        querySelectorAll: (selector) =>
          selector === '[data-current-file-crumb="true"]' ? [crumb] :
            selector === '[data-slot="menu-popup"]' ? menus : [],
      };
      global.getComputedStyle = (node) => ({
        getPropertyValue: (key) => node.style[key] ?? "",
      });
      try {
        return Promise.resolve(callback(args));
      } finally {
        global.document = previousDocument;
        global.getComputedStyle = previousStyle;
      }
    },
  };
}

function reviewPage({
  scope = "Amber review checkpoint",
  file = "review-note.txt",
  deletion = "Vermilion before review",
  addition = "Turquoise after review",
  settled = true,
  menus = [],
} = {}) {
  const node = (textContent, style = {}, rect = { x: 755, y: 80, width: 500, height: 20 }) =>
    ({ ...element(style), textContent, getBoundingClientRect: () => rect });
  const unsafeToken = node("token marker that must not be exported", {
    color: "rgb(12, 13, 14)", "font-family": 'url("file:///a-secret-path")',
  }, { x: 777, y: 120, width: 32, height: 20 });
  const makeLine = (text, y, highlight) => ({
    ...node(text, { "background-color": "color(srgb 0.991 0.939 0.939)" }, { x: 777, y, width: 430, height: 20 }),
    querySelector: (selector) => selector === "span" ? unsafeToken : null,
    querySelectorAll: (selector) => selector === "[data-diff-span]" && highlight ? [unsafeToken] : [],
  });
  const title = node(file);
  const header = node("Synthetic header");
  const host = node("Host text must not be exported");
  const left = makeLine(deletion, 120, true);
  const right = makeLine(addition, 140, false);
  host.shadowRoot = {
    querySelector: (selector) => ({
      "[data-title]": title, "[data-diffs-header]": header,
    })[selector] ?? null,
    querySelectorAll: (selector) => ({
      '[data-line][data-line-type="change-deletion"]': [left],
      '[data-line][data-line-type="change-addition"]': [right],
      '[data-column-number][data-line-type="change-deletion"]':
        [node("1", { color: "rgb(150, 0, 0)" }, { x: 750, y: 120, width: 24, height: 20 })],
    })[selector] ?? [],
  };
  const trigger = node(scope, { opacity: settled ? "1" : "0" }, { x: 750, y: 45, width: 130, height: 24 });
  return {
    evaluate(callback, fixture) {
      const names = ["document", "getComputedStyle", "innerWidth", "innerHeight"];
      const originals = Object.fromEntries(names.map((name) => [name, global[name]]));
      Object.assign(global, {
        innerWidth: 1280, innerHeight: settled ? 800 : 700,
        getComputedStyle: (item) => ({ getPropertyValue: (key) => item.style[key] ?? "" }),
        document: {
          querySelectorAll: (query) => {
            if (query === ".diff-render-surface diffs-container") return [host];
            if (query === '[data-slot="menu-popup"]') return menus;
            if (query === '[aria-label="Diff scope: ' + scope + '"]') return [trigger];
            return [];
          },
        },
      });
      try {
        return Promise.resolve(callback(fixture));
      } finally {
        Object.assign(global, originals);
      }
    },
  };
}

test("review audit requires the expected visible scope, exact file and both code rows", async () => {
  assert.equal(await readReviewStyles(reviewPage({ scope: "Unrelated" }), "committed"), null);
  assert.equal(await readReviewStyles(reviewPage({ file: "same subject but unrelated file" }), "committed"), null);
  assert.equal(await readReviewStyles(reviewPage({ deletion: "Wrong code line" }), "committed"), null);
  assert.equal(await readReviewStyles(reviewPage({ settled: false }), "committed"), null);
  assert.equal(await readReviewStyles(reviewPage(), "__proto__"), null);
  const result = await readReviewStyles(reviewPage(), "committed");
  assert.equal(result.rows.length, 2);
  assert.equal(result.rows[0].highlightCount, 1);
  assert.equal(result.rows[0].firstToken.css.color, "rgb(12, 13, 14)");
  assert.equal(result.rows[0].gutter.rect[1], result.rows[0].body.rect[1]);
  const packed = JSON.stringify(result);
  for (const forbidden of ["Vermilion", "Turquoise", "checkpoint", "review-note", "token marker", "a-secret-path"]) {
    assert.equal(packed.includes(forbidden), false, forbidden);
  }
  const working = await readReviewStyles(reviewPage({
    scope: "Uncommitted", file: "working-review.txt", addition: "Golden working draft",
  }), "working");
  assert.equal(working.rows.length, 1);
  assert.equal(working.rows[0].highlightCount, 0);
});

test("scope and commits geometry only comes from one complete matching popup", async () => {
  function popup(labels) {
    return {
      ...element({ "border-radius": "8px" }),
      querySelectorAll: () => labels.map((label) => ({
        ...element({ "font-size": "14px" }),
        textContent: typeof label === "string" ? label : label.join(" "),
        querySelectorAll: () => typeof label === "string" ? [] :
          label.map((textContent) => ({ textContent })),
      })),
    };
  }
  const menus = [popup(["Changes", "Uncommitted"]), popup(["Commits"])];
  assert.equal(await readReviewStyles(reviewPage({ scope: "Changes", menus }), "scopeMenu"), null);
  menus.push(popup(["Changes", "Uncommitted", "Commits"]));
  const root = await readReviewStyles(reviewPage({ scope: "Changes", menus }), "scopeMenu");
  assert.equal(root.rows.length, 3);
  assert.equal(root.popup.css["border-radius"], "8px");
  menus.push(popup([["Amber review checkpoint", "1h ago", "beef123"]]));
  const commits = await readReviewStyles(reviewPage({ scope: "Changes", menus }), "commitMenu");
  assert.equal(commits.rows.length, 1);
  const serialized = JSON.stringify(commits);
  assert.equal(serialized.includes("beef123"), false);
  assert.equal(serialized.includes("Amber"), false);
});

test("only the expected known file and its preview pane can emit style data", async () => {
  const title = element({ "font-size": "14px", color: "rgb(1,2,3)" });
  const markup = element({}, { p: title, h1: element({ "font-size": "20px" }) });
  const pane = element({}, { ".chat-markdown": markup });
  assert.equal(await readFileStyles(localPage("ignored.md", pane), "prose", FILE_STYLE_STATES.prose), null);
  assert.equal(await readFileStyles(localPage("prose.md", null), "prose", FILE_STYLE_STATES.prose), null);
  const result = await readFileStyles(localPage("prose.md", pane), "prose", FILE_STYLE_STATES.prose);
  assert.deepEqual(result.paragraph.rect, { x: 13.125, y: 24.25, width: 160, height: 66 });
  assert.equal(result.paragraph.css["font-size"], "14px");
  assert.equal(result.paragraph.css.color, "rgb(1,2,3)");
  assert.equal(result.heading.css["font-size"], "20px");
  assert.equal(await readFileStyles(localPage("ignored.md", pane), "prose", "ignored.md"), null);
  assert.equal(await readFileStyles(localPage("prose.md", pane), "constructor", "prose.md"), null);
  const json = JSON.stringify(result);
  assert(!json.includes("unrelated synthetic text"));
  assert(!json.includes("ignored-private-field"));
});

test("table samples come from real header and body selectors, not the other pane controls", async () => {
  const header = element({ padding: "8.8px 12px" });
  const cell = element({ padding: "7.2px 12px" });
  const table = element({ width: "236px" }, { th: header, td: cell });
  const markup = element({}, { table, ".chat-markdown-table-container": element() });
  const pane = element({}, { ".chat-markdown": markup });
  const result = await readFileStyles(localPage("table-layout.md", pane), "table", FILE_STYLE_STATES.table);
  assert.equal(result.root.css.width, "236px");
  assert.equal(result.header.css.padding, "8.8px 12px");
  assert.equal(result.cell.css.padding, "7.2px 12px");
  assert.equal(result.copyButton, null);
});


test("breadcrumb audit requires the matching visible menu and checked synthetic file", async () => {
  const folder = element({ padding: "4px 8px" }, { svg: element({ width: "16px" }) });
  const checkedFile = element({ padding: "4px 8px" });
  const popup = element({ "border-radius": "8px" }, {
    '[data-slot="menu-item"]': folder,
    '[data-slot="menu-radio-item"][aria-current="page"]': checkedFile,
  });
  const pane = element({}, {
    '[data-surface-subheader]': element({ height: "28px" }),
    'button[aria-label="Browse src"]': element({ height: "20px" }),
  });
  folder.textContent = "examples";
  checkedFile.textContent = "a different tab.txt";
  const name = FILE_STYLE_STATES.breadcrumbMenu;
  assert.equal(await readFileStyles(localPage(name, pane, [popup]), "breadcrumbMenu", name), null);
  checkedFile.textContent = name;
  const result = await readFileStyles(localPage(name, pane, [popup]), "breadcrumbMenu", name);
  assert.equal(result.trigger.css.height, "20px");
  assert.equal(result.firstFolderIcon.css.width, "16px");
  assert.equal(result.popup.css["border-radius"], "8px");
  assert(!JSON.stringify(result).includes("examples"));
  assert(!JSON.stringify(result).includes(name));
});

function archiveFocusPage({ breakConfirmFocus = false, wrongInitialFocus = false } = {}) {
  const inputs = [];
  let modalOpen = false;
  let active = "Delete";
  let rowExists = true;
  const control = (name) => ({ async evaluate() {
    if (breakConfirmFocus && name === "Confirm") throw new Error("Missing test node");
    return active === name;
  } });
  const modal = {
    async waitFor({ state }) { assert.equal(modalOpen, state === "visible"); },
    async isVisible() { return modalOpen; },
    getByRole(role, { name, exact }) {
      assert.equal(role, "button");
      assert.ok(exact);
      assert.ok(["Cancel", "Confirm"].includes(name));
      return control(name);
    },
  };
  const remove = {
    ...control("Delete"),
    async isVisible() { return rowExists; },
    async click() {
      assert.ok(rowExists);
      modalOpen = true;
      active = wrongInitialFocus ? "Alert" : "Cancel";
      inputs.push("open fixture Delete dialog");
    },
  };
  return {
    inputs,
    async rowPresent() { return rowExists; },
    keyboard: { async press(key) {
      inputs.push(key);
      if (key === "Tab") active = "Confirm";
      else if (key === "Shift+Tab") active = "Cancel";
      else if (key === "Escape") { modalOpen = false; active = "Delete"; }
      else { rowExists = false; throw new Error("Unexpected activation"); }
    } },
    getByText(name, { exact }) {
      assert.equal(name, "Release launch check");
      assert.ok(exact);
      return {
        async waitFor({ state }) { assert.equal(state, "visible"); assert.ok(rowExists); },
        async isVisible() { return rowExists; },
      };
    },
    getByRole(role, { name, exact }) {
      assert.ok(exact);
      if (role === "alertdialog") {
        assert.equal(name, 'Delete thread "Release launch check"?');
        return modal;
      }
      assert.equal(role, "button");
      assert.equal(name, "Delete Release launch check");
      return remove;
    },
  };
}

test("Archive reference focus checks both tab directions and never activates Confirm", async () => {
  const page = archiveFocusPage();
  assert.deepEqual(await readArchiveConfirmationFocus(page), {
    focusedAfterMount: true,
    tabReachedConfirm: true,
    reverseTabReachedCancel: true,
    archivedRowPreserved: true,
    focusRestoredToDelete: true,
  });
  assert.deepEqual(page.inputs, ["open fixture Delete dialog", "Tab", "Shift+Tab", "Escape"]);
  assert.equal(await page.rowPresent(), true);
});

test("Archive reference records different initial focus instead of inferring Cancel", async () => {
  const page = archiveFocusPage({ wrongInitialFocus: true });
  const result = await readArchiveConfirmationFocus(page);
  assert.equal(result.focusedAfterMount, false);
  assert.equal(result.archivedRowPreserved, true);
  assert.equal(page.inputs.at(-1), "Escape");
});

test("Archive reference safely dismisses a dialog when focus read fails", async () => {
  const page = archiveFocusPage({ breakConfirmFocus: true });
  assert.deepEqual(await readArchiveConfirmationFocus(page), { incomplete: true });
  assert.deepEqual(page.inputs, ["open fixture Delete dialog", "Tab", "Escape"]);
  assert.equal(await page.rowPresent(), true);
});

test("Archive modal geometry keeps fractional boxes but excludes DOM and text", async () => {
  const cancel = element({ "box-shadow": "rgb(27, 78, 216) 0px 0px 0px 2px", "font-family": "ignore-me" });
  const confirm = element();
  const footer = { ...element({ "border-top-width": "1px" }),
    querySelectorAll: (selector) => selector === "button" ? [cancel, confirm] : [] };
  const popup = element({ "box-sizing": "border-box" }, {
    '[data-slot="alert-dialog-header"]': element(),
    '[data-slot="alert-dialog-title"]': element({ "line-height": "27.5px" }),
    '[data-slot="alert-dialog-description"]': element(),
    '[data-slot="alert-dialog-footer"]': footer,
  });
  const modal = { evaluate(callback) {
    const orig = global.getComputedStyle;
    global.getComputedStyle = (node) => ({ getPropertyValue: (name) => node.style[name] ?? "" });
    try { return Promise.resolve(callback(popup)); }
    finally { global.getComputedStyle = orig; }
  } };
  const sample = await readArchiveConfirmationGeometry(modal);
  assert.deepEqual(Object.keys(sample), ["popup", "header", "title", "description", "footer", "cancel", "confirm"]);
  assert.deepEqual(sample.popup.rect, [13.125, 24.25, 160, 66]);
  assert.equal(sample.title.style["line-height"], "27.5px");
  assert.equal(sample.footer.style["border-top-width"], "1px");
  assert.ok(sample.cancel.style["box-shadow"].includes("27, 78, 216"));
  assert.doesNotMatch(JSON.stringify(sample), /ignore-me|ignored-private-field|unrelated synthetic text/);
  footer.querySelectorAll = () => [cancel];
  assert.equal(await readArchiveConfirmationGeometry(modal), null);
});

test("Keybindings editor audit accepts only the unsaved form and bounded style fields", async () => {
  const { readEditorStyles } = require("./reference-keybindings-editor.cjs");
  const title = { ...element(), textContent: "New keybinding" };
  const arrow = element({ color: "rgb(113, 113, 123)" });
  const trigger = element({ "border-radius": "8px", padding: "injected-secret" }, {
    '[data-slot="select-icon"]': arrow,
  });
  const keyControl = element({ opacity: "0.64", "background-color": "transparent" });
  const key = {
    ...element({ "font-size": "14px", "background-color": 'url("file:///secret")' }),
    closest: (selector) => selector === '[data-slot="input-control"]' ? keyControl : null,
    value: "Never include typed content",
  };
  const save = { ...element(), textContent: "Save", disabled: true, getAttribute: () => null };
  const button = (name) => ({
    ...element(),
    getAttribute: (attribute) => attribute === "aria-label" ? name : null,
  });
  const draft = {
    ...element({ "row-gap": "12px", "background-color": "color(srgb 1 1 1 / 0.5)" }, {
      h3: title,
      '[data-slot="select-trigger"]': trigger,
      "input[data-keybinding-capture]": key,
    }),
    firstElementChild: element({ "column-gap": "32px" }),
    querySelectorAll: (selector) => selector === "button" ? [
      save, button("Edit when clause for new keybinding"), button("Cancel new keybinding"),
    ] : [],
  };
  const item = element({ "padding-inline-start": "8px" });
  const list = element({ "max-height": "288px" }, { '[data-slot="select-item"]': item });
  const popup = element({}, { '[data-slot="select-list"]': list });
  const locator = (target) => ({
    evaluate(fn, stage) {
      const original = global.getComputedStyle;
      global.getComputedStyle = (node) => ({
        getPropertyValue: (key) => node.style[key] ?? "",
      });
      try {
        return Promise.resolve(fn(target, stage));
      } finally {
        global.getComputedStyle = original;
      }
    },
  });
  const captured = await readEditorStyles(locator(draft), "draft");
  assert.deepEqual(captured.row.rect, [13.125, 24.25, 160, 66]);
  assert.equal(captured.rowLayout.css["column-gap"], "32px");
  assert.equal(captured.command.css["border-radius"], "8px");
  assert.equal(captured.chevron.css.color, "rgb(113, 113, 123)");
  assert.equal(captured.key.css["font-size"], "14px");
  assert.equal(captured.key.css["background-color"], undefined);
  const json = JSON.stringify(captured);
  for (const forbidden of ["Never include", "ignored-private-field", "New keybinding", "injected-secret", "file:///"]) {
    assert.equal(json.includes(forbidden), false);
  }
  assert.equal((await readEditorStyles(locator(popup), "command")).list.css["max-height"], "288px");
  assert.equal(await readEditorStyles(locator(draft), "unknown"), null);
  save.disabled = false;
  assert.equal(await readEditorStyles(locator(draft), "draft"), null);
});

test("reference keybinding capture uses the Settings section button and reports a disabled create action", async () => {
  const fs = require("node:fs");
  const os = require("node:os");
  const path = require("node:path");
  const { captureReferenceKeybindingsEditor } = require("./reference-keybindings-editor.cjs");
  const folder = fs.mkdtempSync(path.join(os.tmpdir(), "butler-keybinding-audit-"));
  try {
    const prefix = path.join(folder, "fixture");
    const order = [];
    const route = '[data-settings-section="/settings/keybindings"]';
    const active = '[data-settings-section="/settings/keybindings"][aria-current="page"]';
    const page = {
      locator(selector) {
        const node = {
          filter() { return node; },
          locator() { return node; },
          isVisible: async () => false,
          getByRole: () => node,
          click: async () => {
            assert.equal(selector, route);
            order.push("route");
          },
          waitFor: async () => {
            assert.equal(selector, active);
            order.push("active");
          },
        };
        return node;
      },
      getByRole(role, {name}) {
        return {
          async click() {
            assert.equal(role, "button");
            assert.equal(name, "Add keybinding");
            order.push("add");
            throw Error("unpublished token and local path must not enter diagnostics");
          },
        };
      },
    };
    assert.equal(await captureReferenceKeybindingsEditor(page, prefix), false);
    assert.deepEqual(order, ["route", "active", "add"]);
    assert.deepEqual(JSON.parse(fs.readFileSync(prefix + "-audit.json", "utf8")), {step: "add"});
    assert.equal(fs.existsSync(prefix + "-geometry.json"), false);
  } finally {
    fs.rmSync(folder, {recursive: true, force: true});
  }
});

test("command scroll evidence contains only valid viewport and offset numbers", async () => {
  const { readCommandScroll } = require("./reference-keybindings-editor.cjs");
  const sample = (fields) => readCommandScroll({
    evaluate: async (read) => read({ scrollTop: 0, scrollHeight: 702, clientHeight: 288,
      textContent: "private labels", ...fields }),
  });
  assert.deepEqual(await sample({}), { offset: 0, maximum: 414, viewport: 288 });
  assert.deepEqual(await sample({ scrollTop: 414 }), { offset: 414, maximum: 414, viewport: 288 });
  assert.equal(await sample({ scrollTop: 416 }), null);
  assert.equal(await sample({ scrollTop: -2 }), null);
  assert.equal(await sample({ scrollHeight: 288 }), null);
  assert.equal(await sample({ clientHeight: 0 }), null);
});

test("command hover audit marks failures independently and never selects or saves", async () => {
  const fs = require("node:fs");
  const os = require("node:os");
  const path = require("node:path");
  const { captureCommandScroll } = require("./reference-keybindings-editor.cjs");
  const folder = fs.mkdtempSync(path.join(os.tmpdir(), "butler-command-hover-"));
  try {
    const prefix = path.join(folder, "fixture");
    let offset = 0;
    const moves = [];
    const checks = [];
    const client = {
      mouse: { move: async (...coords) => moves.push(coords) },
      waitForFunction: async (predicate, _arg, options) => {
        assert.equal(options.timeout, 6500);
        const initialDocument = global.document;
        global.document = { querySelectorAll: () => [{
          scrollTop: offset, scrollHeight: 702, clientHeight: 288,
        }] };
        try {
          assert.equal(predicate(), false);
          offset = 414;
          assert.equal(predicate(), true);
        } finally {
          global.document = initialDocument;
        }
        return { dispose: async () => checks.push("disposed") };
      },
      screenshot: async ({ path }) => {
        assert.equal(path, prefix + "-hover-end.png");
        assert.equal(fs.existsSync(prefix + "-hover-unverified"), true);
        checks.push("screenshot");
      },
    };
    const popup = { locator(selector) {
      if (selector === '[data-slot="select-list"]') return {
        evaluate: async (read) => read({ scrollTop: offset, scrollHeight: 702, clientHeight: 288 }),
      };
      assert.equal(selector, '[data-slot="select-scroll-down-arrow"]');
      return {
        waitFor: async ({ state }) => checks.push(state),
        boundingBox: async () => ({ x: 662, y: 624, width: 312, height: 24 }),
      };
    } };
    assert.deepEqual(await captureCommandScroll(client, popup, prefix), {
      before: { offset: 0, maximum: 414, viewport: 288 },
      after: { offset: 414, maximum: 414, viewport: 288 }, arrowHeight: 24,
    });
    assert.deepEqual(moves, [[816, 636], [818, 636], [300, 95]]);
    assert.deepEqual(checks, ["visible", "disposed", "hidden", "screenshot"]);
    assert.equal(fs.existsSync(prefix + "-hover-unverified"), false);
    assert.equal(await captureCommandScroll(client, popup, prefix), null);
    assert.equal(moves.length, 3, "do not fake a fresh command menu when already scrolled");
    assert.equal(fs.existsSync(prefix + "-hover-unverified"), true);
  } finally {
    fs.rmSync(folder, { recursive: true, force: true });
  }
});
