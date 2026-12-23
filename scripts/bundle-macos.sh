#!/usr/bin/env bash
# Build Caret.app.  Usage: bundle-macos.sh [rust-target]
set -euo pipefail

ROOT="$(cd "$(dirname "$0")/.." && pwd)"
TARGET="${1:-}"
VERSION="$(sed -n 's/^version = "\(.*\)"/\1/p' "${ROOT}/Cargo.toml" | head -1)"
OUT_DIR="${ROOT}/target/${TARGET:+${TARGET}/}release"
APP_DIR="${OUT_DIR}/Caret.app"

echo "==> Building caret ${VERSION} (release)..."
cargo build --release --manifest-path "${ROOT}/Cargo.toml" ${TARGET:+--target "${TARGET}"}

echo "==> Assembling ${APP_DIR}..."
rm -rf "${APP_DIR}"
mkdir -p "${APP_DIR}/Contents/MacOS" "${APP_DIR}/Contents/Resources"
cp "${OUT_DIR}/caret" "${APP_DIR}/Contents/MacOS/caret"
chmod +x "${APP_DIR}/Contents/MacOS/caret"
cp "${ROOT}/assets/Caret.icns" "${APP_DIR}/Contents/Resources/Caret.icns"

cat > "${APP_DIR}/Contents/Info.plist" <<PLIST
<?xml version="1.0" encoding="UTF-8"?>
<!DOCTYPE plist PUBLIC "-//Apple//DTD PLIST 1.0//EN" "http://www.apple.com/DTDs/PropertyList-1.0.dtd">
<plist version="1.0">
<dict>
  <key>CFBundleName</key><string>Caret</string>
  <key>CFBundleDisplayName</key><string>Caret</string>
  <key>CFBundleIdentifier</key><string>dev.caret.terminal</string>
  <key>CFBundleVersion</key><string>${VERSION}</string>
  <key>CFBundleShortVersionString</key><string>${VERSION}</string>
  <key>CFBundlePackageType</key><string>APPL</string>
  <key>CFBundleExecutable</key><string>caret</string>
  <key>CFBundleIconFile</key><string>Caret</string>
  <key>LSMinimumSystemVersion</key><string>13.0</string>
  <key>NSHighResolutionCapable</key><true/>
  <key>NSSupportsAutomaticGraphicsSwitching</key><true/>
</dict>
</plist>
PLIST

# Ad-hoc signature: seals the bundle, but is not a Developer ID.
codesign --force --sign - "${APP_DIR}"

echo "==> Done: ${APP_DIR}"
