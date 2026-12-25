const test = require("node:test");
const assert = require("node:assert");
const { DEFAULTS, shouldCapture } = require("../shared/filters.js");

const item = { url: "https://files.example.com/a.zip", state: "in_progress", totalBytes: 5e6 };
const take = (i = {}, s = {}) => shouldCapture({ ...item, ...i }, { ...DEFAULTS, ...s });

test("captures ordinary downloads", () => assert.ok(take()));
test("ignores what it must not touch", () => {
  assert.ok(!take({}, { enabled: false }));
  assert.ok(!take({ url: "blob:https://x/1" }));
  assert.ok(!take({ url: "data:text/plain,x" }));
  assert.ok(!take({ incognito: true }));
  assert.ok(!take({ state: "complete" }));
});
test("size, type and site filters", () => {
  assert.ok(!take({}, { minSizeMB: 100 }));
  assert.ok(take({ totalBytes: -1 }, { minSizeMB: 100 }));
  assert.ok(take({}, { extensions: ".zip, iso" }));
  assert.ok(!take({}, { extensions: "mp4" }));
  assert.ok(!take({}, { excluded: "example.com" }));
  assert.ok(take({}, { excluded: "ample.com" }));
  assert.ok(!take({ referrer: "https://bank.test/x" }, { excluded: "bank.test" }));
});
