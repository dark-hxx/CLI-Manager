import assert from "node:assert/strict";
import { test } from "node:test";
import { clipboardFiles, clipboardImageFiles, composerAction, insertAttachmentText, isImageFile, keyBytes, preparePaste } from "./input.ts";

const plain = { ctrl: false, alt: false };
test("keys preserve native menu and application cursor sequences", () => {
  assert.equal(keyBytes("backtab", plain), "\x1b[Z");
  assert.equal(keyBytes("up", plain, true), "\x1bOA");
  assert.equal(keyBytes("down", { ctrl: true, alt: true }), "\x1b[1;7B");
  assert.equal(keyBytes("enter", { ctrl: false, alt: true }), "\x1b\r");
});
test("Chinese candidate confirmation never sends, even with a send modifier", () => {
  assert.equal(composerAction({ key: "Enter", ctrlKey: true, isComposing: true }, false), "none");
  assert.equal(composerAction({ key: "Enter", keyCode: 229 }, false), "none");
  assert.equal(composerAction({ key: "Enter" }, true), "newline");
  assert.equal(composerAction({ key: "Enter" }, false), "send");
  assert.equal(composerAction({ key: "Enter", metaKey: true }, true), "send");
});
test("paste strips injected boundary markers and refuses unbracketed multiline commands", () => {
  assert.equal(preparePaste("hello\x1b[201~oops", true), "\x1b[200~hellooops\x1b[201~");
  assert.throws(() => preparePaste("one\ntwo", false), /multiline/);
  assert.equal(preparePaste("hello", false), "hello");
});

test("clipboardImageFiles prefers items without duplicating files and skips text-only pastes", () => {
  const shot = { name: "image.png", type: "image/png" };
  const extOnly = { name: "capture.webp", type: "" };
  const text = { kind: "string", type: "text/plain", getAsFile: () => null };
  assert.deepEqual(clipboardImageFiles({ items: [text, { kind: "file", type: "image/png", getAsFile: () => shot }], files: [shot] }), [shot]);
  assert.deepEqual(clipboardImageFiles({ items: [text], files: [shot] }), [shot]);
  assert.deepEqual(clipboardImageFiles({ items: [{ kind: "file", type: "", getAsFile: () => extOnly }], files: [] }), [extOnly]);
  assert.deepEqual(clipboardImageFiles({ items: [text], files: [] }), []);
});

test("clipboardFiles extracts images and general files without duplicating items and reports image predicate", () => {
  const shot = { name: "image.png", type: "image/png" };
  const pdf = { name: "spec.pdf", type: "application/pdf" };
  const archive = { name: "logs.tar.gz", type: "" };
  const text = { kind: "string", type: "text/plain", getAsFile: () => null };
  assert.equal(isImageFile(shot), true);
  assert.equal(isImageFile(pdf), false);
  assert.deepEqual(
    clipboardFiles({
      items: [text, { kind: "file", type: "application/pdf", getAsFile: () => pdf }, { kind: "file", type: "image/png", getAsFile: () => shot }],
      files: [pdf, shot],
    }),
    [pdf, shot],
  );
  assert.deepEqual(clipboardFiles({ items: [text], files: [archive] }), [archive]);
  assert.deepEqual(clipboardFiles({ items: [text], files: [] }), []);
});

test("insertAttachmentText spaces adjacent tokens at caret and respects draft limit", () => {
  assert.deepEqual(insertAttachmentText("", [0, 0], "/tmp/a.png", 100), { text: "/tmp/a.png", caret: 10 });
  assert.deepEqual(insertAttachmentText("check issue", [5, 5], "/tmp/a.png", 100), { text: "check /tmp/a.png issue", caret: 16 });
  assert.equal(insertAttachmentText("hello", [5, 5], "/tmp/a.png", 10), null);
});
