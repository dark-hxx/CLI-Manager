import assert from "node:assert/strict";
import { test } from "node:test";
import {
  ATTACHMENT_PREVIEW_LIMIT,
  composePromptWithAttachments,
  dataUrlFromBase64,
  extractAttachmentFileName,
  getAttachmentPreview,
  isImageAttachmentFileName,
  isSafeAttachmentFileName,
  loadAttachmentPreview,
  parsePromptAttachments,
  rememberAttachmentPreview,
} from "./attachments.ts";
import { deferred } from "../tests/reactHarness.mjs";

test("extractAttachmentFileName extracts safe single-segment filenames across Windows, WSL, Unix and <image> tags", () => {
  assert.equal(extractAttachmentFileName("'C:\\Users\\1\\.cli-manager\\attachments\\shot.png'"), "shot.png");
  assert.equal(extractAttachmentFileName("'C:\\Users\\John Doe\\.cli-manager\\attachments\\clip''1.png'"), "clip'1.png");
  assert.equal(extractAttachmentFileName('"C:\\Users\\1\\.cli-manager\\attachments\\shot.jpeg"'), "shot.jpeg");
  assert.equal(extractAttachmentFileName("D:\\CLI-Manager\\data\\attachments\\preview.webp"), "preview.webp");
  assert.equal(extractAttachmentFileName("/home/dev/.cli-manager/attachments/screen.png"), "screen.png");
  assert.equal(extractAttachmentFileName("'/Users/dev/.cli-manager/attachments/anim.gif'"), "anim.gif");
  assert.equal(extractAttachmentFileName("/mnt/c/Users/1/.cli-manager/attachments/capture.bmp"), "capture.bmp");
  assert.equal(extractAttachmentFileName("'/mnt/d/CLI-Manager/data/attachments/shot-2.png'"), "shot-2.png");
  assert.equal(
    extractAttachmentFileName('<image path="C:\\Users\\1\\.cli-manager\\attachments\\tag-1.png" name="[Image #1]"></image>'),
    "tag-1.png",
  );
  assert.equal(
    extractAttachmentFileName('<image name="tag-2.jpg" path=\'/mnt/c/Users/1/.cli-manager/attachments/tag-2.jpg\' />'),
    "tag-2.jpg",
  );
  assert.equal(extractAttachmentFileName('<image name="direct-name.png">'), "direct-name.png");
});

test("extractAttachmentFileName extracts general attachment files while imageOnly filters non-images and rejects traversal", () => {
  assert.equal(extractAttachmentFileName("'C:\\Users\\1\\.cli-manager\\attachments\\..\\secret.png'"), null);
  assert.equal(extractAttachmentFileName("/home/dev/.cli-manager/attachments/../secret.png"), null);
  assert.equal(extractAttachmentFileName("/home/dev/.cli-manager/attachments/sub/shot.png"), null);
  assert.equal(extractAttachmentFileName("'C:\\Users\\1\\.cli-manager\\attachments\\notes.txt'"), "notes.txt");
  assert.equal(extractAttachmentFileName("'C:\\Users\\1\\.cli-manager\\attachments\\notes.txt'", { imageOnly: true }), null);
  assert.equal(extractAttachmentFileName('"/mnt/c/Users/1/.cli-manager/attachments/report final.pdf"'), "report final.pdf");
  assert.equal(extractAttachmentFileName("src/attachments/shot.png"), null);
  assert.equal(extractAttachmentFileName("/home/dev/my-project/attachments/shot.png"), null);
  assert.equal(extractAttachmentFileName('<image name="[Image #1]"></image>'), null);
  assert.equal(extractAttachmentFileName('<image path="C:\\Users\\1\\.cli-manager\\attachments\\..\\evil.png" name="evil.png">'), null);
  assert.equal(
    extractAttachmentFileName("'C:\\Users\\1\\.cli-manager\\attachments\\a.png' 'C:\\Users\\1\\.cli-manager\\attachments\\b.png'"),
    null,
  );
  assert.equal(isSafeAttachmentFileName(".."), false);
  assert.equal(isSafeAttachmentFileName(".png"), false);
  assert.equal(isSafeAttachmentFileName("a/b.png"), false);
  assert.equal(isSafeAttachmentFileName("valid-1.png"), true);
  assert.equal(isSafeAttachmentFileName("notes.txt"), true);
  assert.equal(isImageAttachmentFileName("notes.txt"), false);
  assert.equal(isImageAttachmentFileName("valid-1.png"), true);
});

test("parsePromptAttachments strips attachment tokens cleanly without corrupting prompt text, newlines or code blocks", () => {
  const imageOnly = parsePromptAttachments("'C:\\Users\\1\\.cli-manager\\attachments\\only.png'");
  assert.equal(imageOnly.text, "");
  assert.deepEqual(imageOnly.attachments.map((a) => a.fileName), ["only.png"]);

  const multi = parsePromptAttachments([
    "'C:\\Users\\John Doe\\.cli-manager\\attachments\\first.png' /mnt/c/Users/1/.cli-manager/attachments/second.jpg",
    "",
    "Please inspect:",
    "",
    "  1. header alignment",
    "  2. dark theme border",
  ].join("\n"));
  assert.deepEqual(multi.attachments.map((a) => a.fileName), ["first.png", "second.jpg"]);
  assert.equal(multi.text, "Please inspect:\n\n  1. header alignment\n  2. dark theme border");

  const tagged = parsePromptAttachments(
    '<image path="/home/dev/.cli-manager/attachments/a.png" name="[Image #1]"></image>\n<image path="/home/dev/.cli-manager/attachments/b.webp" name="[Image #2]"></image>\nCompare these two.',
  );
  assert.deepEqual(tagged.attachments.map((a) => a.fileName), ["a.png", "b.webp"]);
  assert.equal(tagged.text, "Compare these two.");

  const withCode = parsePromptAttachments([
    "'C:\\Users\\1\\.cli-manager\\attachments\\real.png'",
    "Check `'C:\\Users\\1\\.cli-manager\\attachments\\inline.png'` and https://example.com/.cli-manager/attachments/url.png:",
    "```powershell",
    "Get-Item 'C:\\Users\\1\\.cli-manager\\attachments\\fenced.png'",
    "```",
  ].join("\n"));
  assert.deepEqual(withCode.attachments.map((a) => a.fileName), ["real.png"]);
  assert.equal(withCode.text, [
    "Check `'C:\\Users\\1\\.cli-manager\\attachments\\inline.png'` and https://example.com/.cli-manager/attachments/url.png:",
    "```powershell",
    "Get-Item 'C:\\Users\\1\\.cli-manager\\attachments\\fenced.png'",
    "```",
  ].join("\n"));

  const deduplicated = parsePromptAttachments(
    "look at /home/dev/.cli-manager/attachments/dup.png and /home/dev/.cli-manager/attachments/dup.png here",
  );
  assert.deepEqual(deduplicated.attachments.map((a) => a.fileName), ["dup.png"]);
  assert.equal(deduplicated.text, "look at and here");
});

test("composePromptWithAttachments combines attachments and text safely without forcing newlines", () => {
  assert.equal(composePromptWithAttachments([{ pasteText: "'C:\\att\\a.png'" }], ""), "'C:\\att\\a.png'");
  assert.equal(
    composePromptWithAttachments([{ pasteText: "'C:\\att\\a.png'" }, "'C:\\att\\b.png'"], "explain"),
    "'C:\\att\\a.png' 'C:\\att\\b.png' explain",
  );
  assert.equal(
    composePromptWithAttachments([{ pasteText: "'C:\\att\\a.png'" }], "line 1\nline 2"),
    "'C:\\att\\a.png' line 1\nline 2",
  );
  assert.equal(composePromptWithAttachments([], "plain text"), "plain text");
  assert.equal(dataUrlFromBase64("YWJj", "shot.png"), "data:image/png;base64,YWJj");
});

test("attachment preview cache bounds at 64 LRU entries and deduplicates in-flight terminal.read_attachment calls", async () => {
  for (let index = 0; index < ATTACHMENT_PREVIEW_LIMIT + 5; index += 1) {
    rememberAttachmentPreview(`lru-${index}.png`, `data:image/png;base64,${index}`);
  }
  assert.equal(getAttachmentPreview("lru-0.png"), undefined);
  assert.equal(getAttachmentPreview("lru-4.png"), undefined);
  assert.equal(getAttachmentPreview("lru-5.png"), "data:image/png;base64,5");
  rememberAttachmentPreview("lru-extra.png", "data:image/png;base64,extra");
  // lru-5.png was bumped on read, so lru-6.png is evicted instead.
  assert.equal(getAttachmentPreview("lru-5.png"), "data:image/png;base64,5");
  assert.equal(getAttachmentPreview("lru-6.png"), undefined);

  // Reject unsafe keys or non-image URLs.
  rememberAttachmentPreview("../evil.png", "data:image/png;base64,x");
  assert.equal(getAttachmentPreview("../evil.png"), undefined);
  rememberAttachmentPreview("bad-url.png", "javascript:alert(1)");
  assert.equal(getAttachmentPreview("bad-url.png"), undefined);

  // Deduplicate concurrent requests for the same attachment.
  const flight = deferred();
  let calls = 0;
  const run = async (kind, payload) => {
    calls += 1;
    assert.equal(kind, "terminal.read_attachment");
    assert.equal(payload.fileName, "dedup-shot.png");
    return flight.promise;
  };
  const p1 = loadAttachmentPreview("dedup-shot.png", run, "u:d");
  const p2 = loadAttachmentPreview("dedup-shot.png", run, "u:d");
  assert.equal(calls, 1);
  flight.resolve({ dataBase64: "AAAA", mimeType: "image/png", sizeBytes: 3 });
  assert.deepEqual(await Promise.all([p1, p2]), ["data:image/png;base64,AAAA", "data:image/png;base64,AAAA"]);
  // Subsequent call uses the populated cache without invoking run.
  assert.equal(await loadAttachmentPreview("dedup-shot.png", run, "u:d"), "data:image/png;base64,AAAA");
  assert.equal(calls, 1);

  // Errors return null cleanly and release the in-flight slot.
  let failCalls = 0;
  const failingRun = async () => {
    failCalls += 1;
    throw new Error("attachment_not_found");
  };
  assert.equal(await loadAttachmentPreview("expired-shot.png", failingRun, "u:d"), null);
  assert.equal(failCalls, 1);
  assert.equal(await loadAttachmentPreview("expired-shot.png", async () => ({
    dataBase64: "BBBB", mimeType: "image/jpeg", sizeBytes: 3,
  }), "u:d"), "data:image/jpeg;base64,BBBB");

  // Mixed image + non-image files carry kind tags and skip preview caching/fetching for non-images.
  const mixed = parsePromptAttachments([
    "'C:\\Users\\1\\.cli-manager\\attachments\\shot.png'",
    '"C:\\Users\\1\\.cli-manager\\attachments\\spec.pdf"',
    "/mnt/c/Users/1/.cli-manager/attachments/trace.log",
    "/home/dev/.cli-manager/attachments/notes.txt",
    "",
    "Review attached spec and log.",
  ].join("\n"));
  assert.deepEqual(
    mixed.attachments.map((item) => ({ fileName: item.fileName, kind: item.kind })),
    [
      { fileName: "shot.png", kind: "image" },
      { fileName: "spec.pdf", kind: "file" },
      { fileName: "trace.log", kind: "file" },
      { fileName: "notes.txt", kind: "file" },
    ],
  );
  assert.equal(mixed.text, "Review attached spec and log.");
  rememberAttachmentPreview("notes.txt", "data:image/png;base64,AAAA");
  assert.equal(getAttachmentPreview("notes.txt"), undefined);
  let nonImageReads = 0;
  assert.equal(await loadAttachmentPreview("notes.txt", async () => { nonImageReads += 1; return null; }), null);
  assert.equal(nonImageReads, 0);
});
