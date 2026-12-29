#!/usr/bin/env node
// Write assets/themes.json: the themes that T3 Code v0.1.11 comes with, in
// its own theme file format, after its two standard color sets.
//
// usage: node --experimental-strip-types scripts/export-themes.mjs T3CODE_DIR
import { writeFileSync } from "node:fs";
import { resolve } from "node:path";
import { pathToFileURL } from "node:url";

const source = resolve(process.argv[2], "packages/shared/src/themePalettes.ts");
const palettes = await import(pathToFileURL(source).href);
const file = ({ id, label, appearance, colors, variants }) => ({
  version: 1,
  id,
  name: label,
  appearance,
  colors,
  ...(variants ? { variants } : {}),
});
const standard = {
  id: "t3-code",
  label: "T3 Code",
  appearance: "light",
  colors: palettes.T3_CODE_LIGHT_THEME_COLORS,
  variants: { dark: palettes.T3_CODE_DARK_THEME_COLORS },
};
const { T3_CHAT_THEME, GROVE_THEME, OCEAN_THEME, EMBER_THEME, IRIS_THEME } = palettes;
const themes = [standard, T3_CHAT_THEME, GROVE_THEME, OCEAN_THEME, EMBER_THEME, IRIS_THEME];
writeFileSync("assets/themes.json", `${JSON.stringify(themes.map(file), null, 1)}\n`);
