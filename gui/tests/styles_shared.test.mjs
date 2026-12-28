import assert from "node:assert/strict";
import test from "node:test";
import { readFileSync } from "node:fs";
import { dirname, join } from "node:path";
import { fileURLToPath } from "node:url";

// Contract test for shared dialog declarations and status-color selectors.
// Grouping selectors must keep every selector's declarations and specificity
// equivalent to the former individual rules.

const distDir = join(dirname(fileURLToPath(import.meta.url)), "..", "dist");
const css = readFileSync(join(distDir, "styles.css"), "utf8");

function parseRules(source) {
  const stripped = source.replace(/\/\*[\s\S]*?\*\//g, "");
  const rules = [];
  for (const match of stripped.matchAll(/([^{}]+)\{([^{}]*)\}/g)) {
    const selectors = match[1]
      .split(",")
      .map((part) => part.trim())
      .filter(Boolean);
    const declarations = {};
    for (const part of match[2].split(";")) {
      const colon = part.indexOf(":");
      if (colon < 0) continue;
      declarations[part.slice(0, colon).trim()] = part.slice(colon + 1).trim();
    }
    rules.push({ selectors, declarations });
  }
  return rules;
}

function declarationsFor(rules, selector) {
  const merged = {};
  for (const rule of rules) {
    if (rule.selectors.includes(selector)) Object.assign(merged, rule.declarations);
  }
  return merged;
}

function assertGrouped(rules, selectors) {
  const rule = rules.find((candidate) =>
    selectors.every((selector) => candidate.selectors.includes(selector))
  );
  assert.ok(rule, `expected a shared rule for ${selectors.join(", ")}`);
  return rule.declarations;
}

const rules = parseRules(css);

test("report and OCR dialogs share base frame, backdrop, and heading declarations", () => {
  const base = assertGrouped(rules, ["#report-dialog", "#ocr-engine-dialog"]);
  assert.equal(base.padding, "20px 22px");
  assert.equal(base.border, "1px solid #d7dce3");
  assert.equal(base["border-radius"], "10px");
  assert.equal(base.background, "#f9fafb");
  assert.equal(base.color, "#14171f");
  assert.equal(base["font-family"], "inherit");

  const dark = assertGrouped(rules, [
    '#report-dialog[data-scheme="dark"]',
    '#ocr-engine-dialog[data-scheme="dark"]',
  ]);
  assert.equal(dark["border-color"], "#2a2f3b");
  assert.equal(dark.background, "#171a21");
  assert.equal(dark.color, "#f1f3f7");
  assert.equal(dark["color-scheme"], "dark");

  const backdrop = assertGrouped(rules, [
    "#report-dialog::backdrop",
    "#ocr-engine-dialog::backdrop",
  ]);
  assert.equal(backdrop.background, "rgba(10, 12, 18, 0.45)");

  const heading = assertGrouped(rules, ["#report-dialog h2", "#ocr-engine-dialog h2"]);
  assert.equal(heading.margin, "0 0 8px");
  assert.equal(heading["font-size"], "var(--text-lg)");

  const note = assertGrouped(rules, [
    '#report-dialog[data-scheme="dark"] .report-note',
    '#ocr-engine-dialog[data-scheme="dark"] .report-note',
  ]);
  assert.equal(note.color, "#9ca5b7");
});

test("report and OCR dialogs keep their distinct widths and report scroll behavior", () => {
  const report = declarationsFor(rules, "#report-dialog");
  assert.equal(report.width, "min(560px, calc(100vw - 48px))");
  assert.equal(report["max-height"], "calc(100vh - 96px)");
  assert.equal(report["overflow-y"], "auto");

  const ocr = declarationsFor(rules, "#ocr-engine-dialog");
  assert.equal(ocr.width, "min(480px, calc(100vw - 48px))");
});

test("error state selectors share one declaration", () => {
  const selectors = [
    ".option-status.is-error",
    ".verdict-status.is-drop",
    ".log-error",
    ".status-line.is-error",
  ];
  const shared = assertGrouped(rules, selectors);
  assert.equal(shared.color, "var(--err-text)");
  for (const selector of selectors) {
    assert.equal(declarationsFor(rules, selector).color, "var(--err-text)", selector);
  }
});

test("ready/split state selectors share one declaration", () => {
  const selectors = [".option-status.is-ready", ".verdict-status.is-split", ".log-split"];
  const shared = assertGrouped(rules, selectors);
  assert.equal(shared.color, "var(--ok-text)");
  for (const selector of selectors) {
    assert.equal(declarationsFor(rules, selector).color, "var(--ok-text)", selector);
  }
});
