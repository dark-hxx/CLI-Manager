import assert from "node:assert/strict";
import { readFileSync } from "node:fs";
import { createRequire } from "node:module";
import test from "node:test";
import vm from "node:vm";

const require = createRequire(import.meta.url);
const ts = require("typescript");

function loadBrowserAccess() {
  const source = readFileSync(new URL("./BrowserAccess.tsx", import.meta.url), "utf8");
  const code = ts.transpileModule(source, {
    compilerOptions: { module: ts.ModuleKind.CommonJS, target: ts.ScriptTarget.ES2022, jsx: ts.JsxEmit.ReactJSX },
  }).outputText;
  const exports = {};
  vm.runInNewContext(code, {
    exports,
    require: (id) => {
      if (id === "react") return { useEffect() {}, useState: (v) => [v, () => {}] };
      if (id === "react/jsx-runtime") return { jsx: () => null, jsxs: () => null, Fragment: "Fragment" };
      if (id === "qrcode.react") return { QRCodeSVG: "QRCodeSVG" };
      if (id === "./webClient") return { webClient: {} };
      throw new Error(`Unexpected dependency: ${id}`);
    },
  });
  return exports;
}

const { isBrowserMobileQrReachable } = loadBrowserAccess();

test("Web MobileQr allows HTTPS hosts and explicitly trusted non-loopback HTTP hosts", () => {
  assert.equal(isBrowserMobileQrReachable("https:", "cli.example.com", false), true);
  assert.equal(isBrowserMobileQrReachable("https:", "192.168.1.8", false), true);
  assert.equal(isBrowserMobileQrReachable("http:", "192.168.1.8", true), true);
  assert.equal(isBrowserMobileQrReachable("http:", "100.64.0.2", true), true);
  assert.equal(isBrowserMobileQrReachable("http:", "192.168.1.8", false), false);
  assert.equal(isBrowserMobileQrReachable("http:", "192.168.1.8", undefined), false);
});

test("Web MobileQr always blocks loopback hosts even on HTTPS or trustedNetwork", () => {
  for (const host of ["localhost", "LOCALHOST", "app.localhost", "127.0.0.1", "127.10.2.3", "::1", "[::1]", ""]) {
    assert.equal(isBrowserMobileQrReachable("https:", host, true), false, `https ${host}`);
    assert.equal(isBrowserMobileQrReachable("http:", host, true), false, `http ${host}`);
  }
});
