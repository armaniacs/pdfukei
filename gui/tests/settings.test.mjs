import assert from "node:assert/strict";
import test from "node:test";

import {
  DEFAULT_OPTIONS,
  SETTINGS_STORAGE_KEY,
  loadSettings,
  sanitizeOptions,
  sanitizeSettings,
  saveSettings,
} from "../dist/settings.js";

function createMemoryStorage(initial = {}) {
  const store = new Map(Object.entries(initial));
  return {
    getItem(key) {
      return store.has(key) ? store.get(key) : null;
    },
    setItem(key, value) {
      store.set(key, String(value));
    },
    dump() {
      return Object.fromEntries(store.entries());
    },
  };
}

test("roundtrips custom options and outputDir", () => {
  const storage = createMemoryStorage();
  const custom = {
    options: {
      directionMode: "rtl",
      ratio: 1.45,
      overlap: 0.025,
      noVisual: true,
      gutterThreshold: 24,
      dropBlankPages: false,
      pruneDroppedPages: true,
      redactHidden: true,
    },
    outputDir: "/Users/example/output",
  };

  assert.equal(saveSettings(custom, storage), true);
  assert.ok(storage.getItem(SETTINGS_STORAGE_KEY));

  const restored = loadSettings(storage);
  assert.deepEqual(restored, custom);
});

test("falls back to defaults on corrupted JSON, null, or unexpected shapes", () => {
  for (const raw of ["{broken", "null", "[]", '"hello"', "42", ""]) {
    const storage = createMemoryStorage({ [SETTINGS_STORAGE_KEY]: raw });
    assert.deepEqual(loadSettings(storage), {
      options: { ...DEFAULT_OPTIONS },
      outputDir: null,
    });
  }
});

test("sanitizes out-of-range numbers, unknown directionMode, wrong types, and blank outputDir", () => {
  const sanitized = sanitizeSettings({
    options: {
      directionMode: "top-to-bottom",
      ratio: 0.5,
      overlap: 0.5,
      noVisual: "yes",
      gutterThreshold: 99,
      dropBlankPages: 0,
      pruneDroppedPages: "yes",
      redactHidden: "yes",
    },
    outputDir: "   ",
  });

  assert.deepEqual(sanitized, {
    options: { ...DEFAULT_OPTIONS },
    outputDir: null,
  });

  assert.equal(sanitizeOptions({ ratio: Number.NaN }).ratio, DEFAULT_OPTIONS.ratio);
  assert.equal(sanitizeOptions({ ratio: 2.5 }).ratio, DEFAULT_OPTIONS.ratio);
  assert.equal(sanitizeOptions({ ratio: 1.0 }).ratio, 1.0);
  assert.equal(sanitizeOptions({ ratio: 2.0 }).ratio, 2.0);
  assert.equal(sanitizeOptions({ overlap: -0.01 }).overlap, DEFAULT_OPTIONS.overlap);
  assert.equal(sanitizeOptions({ overlap: 0.16 }).overlap, DEFAULT_OPTIONS.overlap);
  assert.equal(sanitizeOptions({ overlap: 0.15 }).overlap, 0.15);
  assert.equal(sanitizeOptions({ gutterThreshold: 4 }).gutterThreshold, DEFAULT_OPTIONS.gutterThreshold);
  assert.equal(sanitizeOptions({ gutterThreshold: 40 }).gutterThreshold, 40);
  assert.equal(sanitizeOptions({}).pruneDroppedPages, false);
  assert.equal(sanitizeOptions({ pruneDroppedPages: true }).pruneDroppedPages, true);
  assert.equal(sanitizeOptions({ pruneDroppedPages: "yes" }).pruneDroppedPages, false);
  assert.equal(sanitizeOptions({}).redactHidden, false);
  assert.equal(sanitizeOptions({ redactHidden: true }).redactHidden, true);
  assert.equal(sanitizeOptions({ redactHidden: "yes" }).redactHidden, false);
});

test("handles storage exceptions gracefully without throwing", () => {
  const brokenStorage = {
    getItem() {
      throw new Error("quota/security error");
    },
    setItem() {
      throw new Error("quota/security error");
    },
  };

  assert.deepEqual(loadSettings(brokenStorage), {
    options: { ...DEFAULT_OPTIONS },
    outputDir: null,
  });
  assert.equal(saveSettings({ options: DEFAULT_OPTIONS, outputDir: "/tmp" }, brokenStorage), false);
});

test("resetting options and outputDir overwrites persisted values cleanly", () => {
  const storage = createMemoryStorage();
  saveSettings(
    {
      options: {
        directionMode: "ltr",
        ratio: 1.8,
        overlap: 0.05,
        noVisual: true,
        gutterThreshold: 12,
        dropBlankPages: false,
        pruneDroppedPages: true,
      },
      outputDir: "/tmp/custom",
    },
    storage
  );

  saveSettings({ options: DEFAULT_OPTIONS, outputDir: null }, storage);
  assert.deepEqual(loadSettings(storage), {
    options: { ...DEFAULT_OPTIONS },
    outputDir: null,
  });
});
