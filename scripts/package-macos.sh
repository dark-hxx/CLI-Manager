#!/bin/bash
# Local Apple Silicon build. No upload, notarization or installation.
set -euo pipefail
cd "$(dirname "$0")/.."
if [[ "$(uname -s)" != Darwin || "$(uname -m)" != arm64 ]]; then
    echo "Run on an Apple Silicon Mac with Xcode and Metal installed." >&2
    exit 1
fi

target=aarch64-apple-darwin
market=packaging/marketplace.json
[[ -f "$market" && -s "$market" && ! -L "$market" ]] || { echo "Missing or invalid $market" >&2; exit 1; }
export CARGO_TARGET_DIR="$PWD/target"
version=$(cargo metadata --locked --no-deps --format-version 1 |
    python3 -c 'import json,sys; print(next(p["version"] for p in json.load(sys.stdin)["packages"] if p["name"] == "cli-manager"))')
cargo build --release --locked --bin cli-manager --target "$target"
stage=$(mktemp -d "$CARGO_TARGET_DIR/mac-stage.XXXXXXXX")
trap 'rm -rf -- "$stage"' EXIT
app="$stage/image/CLI-Manager.app"
resources="$app/Contents/Resources"
bin="$app/Contents/MacOS/cli-manager"
mkdir -p "$resources" "$(dirname "$bin")" "$stage/AppIcon.iconset"
install -m 755 "$CARGO_TARGET_DIR/$target/release/cli-manager" "$bin"
install -m 644 "$market" "$resources/marketplace.json"
cmp "$market" "$resources/marketplace.json"
python3 packaging/notices.py "$resources/THIRD-PARTY.txt" "$bin" "$version" "$target"
for size in 16 32 128 256 512; do
    for scale in 1 2; do
        suffix=""
        if [[ $scale == 2 ]]; then suffix="@2x"; fi
        sips -z "$((size*scale))" "$((size*scale))" assets/app-128.png \
            --out "$stage/AppIcon.iconset/icon_${size}x${size}${suffix}.png" >/dev/null
    done
done
iconutil -c icns "$stage/AppIcon.iconset" -o "$resources/AppIcon.icns"
python3 - "$app/Contents/Info.plist" "$version" <<'PY'
import plistlib, sys
with open(sys.argv[1], "wb") as f:
    plistlib.dump(dict(
        CFBundleIdentifier="io.github.cli-manager.gpui",
        CFBundleName="CLI-Manager", CFBundleExecutable="cli-manager",
        CFBundleIconFile="AppIcon", CFBundlePackageType="APPL",
        CFBundleShortVersionString=sys.argv[2], CFBundleVersion=sys.argv[2],
        NSHighResolutionCapable=True,
    ), f)
PY
plutil -lint "$app/Contents/Info.plist"
codesign --force --sign - "$app"
codesign --verify --strict --verbose "$app"
"$bin" --check-text-rendering
CLI_MANAGER_TEST_BINARY="$bin" cargo test --locked --bin cli-manager -- \
    --ignored --test-threads=1 signed_bundle_callbacks_after_move mac_hook_binary_roundtrip_codex_protocols
ln -s /Applications "$stage/image/Applications"
hdiutil create -volname "CLI-Manager" -srcfolder "$stage/image" -format UDZO "$stage/test.dmg"
hdiutil verify "$stage/test.dmg"
mkdir -p "$CARGO_TARGET_DIR/mac-preview"
out="$CARGO_TARGET_DIR/mac-preview/CLI-Manager-$version-arm64.dmg"
mv "$stage/test.dmg" "$out"
shasum -a 256 "$out"
