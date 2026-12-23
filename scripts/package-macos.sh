#!/usr/bin/env bash
# Build dist/<name>.dmg and dist/<name>.pkg.  Usage: package-macos.sh [rust-target] [name]
set -euo pipefail

ROOT="$(cd "$(dirname "$0")/.." && pwd)"
TARGET="${1:-}"
NAME="${2:-caret-macos-$(uname -m)}"
VERSION="$(sed -n 's/^version = "\(.*\)"/\1/p' "${ROOT}/Cargo.toml" | head -1)"
APP="${ROOT}/target/${TARGET:+${TARGET}/}release/Caret.app"
DIST="${ROOT}/dist"

"${ROOT}/scripts/bundle-macos.sh" ${TARGET:+"${TARGET}"}

WORK="$(mktemp -d)"
trap 'rm -rf "${WORK}"' EXIT
mkdir -p "${DIST}" "${WORK}/dmg" "${WORK}/root"

echo "==> ${NAME}.dmg"
ditto "${APP}" "${WORK}/dmg/Caret.app"
ln -s /Applications "${WORK}/dmg/Applications"
hdiutil create -quiet -ov -volname Caret -srcfolder "${WORK}/dmg" \
  -format UDZO "${DIST}/${NAME}.dmg"

echo "==> ${NAME}.pkg"
ditto "${APP}" "${WORK}/root/Caret.app"
pkgbuild --analyze --root "${WORK}/root" "${WORK}/components.plist" >/dev/null
# Otherwise the installer may update a copy found elsewhere on disk.
plutil -replace 0.BundleIsRelocatable -bool NO "${WORK}/components.plist"
pkgbuild --quiet --root "${WORK}/root" --component-plist "${WORK}/components.plist" \
  --identifier dev.caret.terminal --version "${VERSION}" \
  --install-location /Applications "${DIST}/${NAME}.pkg"

echo "==> Done: ${DIST}/${NAME}.{dmg,pkg}"
