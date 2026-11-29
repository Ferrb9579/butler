"use strict";

const assert = require("node:assert/strict");
const test = require("node:test");
const { FILE_STYLE_STATES, readFileStyles } = require("./diagnose-reference-find.cjs");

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
