#!/usr/bin/env bash
set -euo pipefail

VERSION=""
TARGET="aarch64-apple-darwin"
OUT_DIR="release"
SKIP_BUILD=0
SKIP_DMG=0

while [ "$#" -gt 0 ]; do
  case "$1" in
    --version)
      VERSION="${2:?--version requires a value}"
      shift 2
      ;;
    --target)
      TARGET="${2:?--target requires a value}"
      shift 2
      ;;
    --out-dir)
      OUT_DIR="${2:?--out-dir requires a value}"
      shift 2
      ;;
    --skip-build)
      SKIP_BUILD=1
      shift
      ;;
    --skip-dmg)
      SKIP_DMG=1
      shift
      ;;
    -h|--help)
      echo "Usage: $0 [--version <ver>] [--target <triple>] [--out-dir <dir>] [--skip-build] [--skip-dmg]"
      exit 0
      ;;
    *)
      echo "Unknown option: $1" >&2
      exit 1
      ;;
  esac
done

case "$TARGET" in
  aarch64-apple-darwin)
    ARCH_LABEL="aarch64"
    DMG_ARCH="arm64"
    FILE_ARCH="arm64"
    ;;
  x86_64-apple-darwin)
    ARCH_LABEL="x86_64"
    DMG_ARCH="x64"
    FILE_ARCH="x86_64"
    ;;
  *)
    echo "Unsupported macOS target: $TARGET" >&2
    exit 1
    ;;
esac

SCRIPT_DIR="$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd)"
REPO_ROOT="$(cd "$SCRIPT_DIR/.." && pwd)"
cd "$REPO_ROOT"

META_JSON="$(python3 - <<'PY'
import json
with open("nsh.json", "r", encoding="utf-8") as f:
    meta = json.load(f)
updater = meta.get("updater") or {}
print(json.dumps({
    "name": meta["name"],
    "id": meta["id"],
    "version": meta["version"],
    "build": meta.get("build", 1),
    "icon": meta.get("icon", "icon.png"),
    "appearance": meta.get("appearance"),
    "singleInstance": bool(meta.get("singleInstance", False)),
    "updater": updater,
}))
PY
)"

APP_NAME="$(python3 -c 'import json,sys; print(json.loads(sys.argv[1])["name"])' "$META_JSON")"
META_VERSION="$(python3 -c 'import json,sys; print(json.loads(sys.argv[1])["version"])' "$META_JSON")"
ICON_PATH="$(python3 -c 'import json,sys; print(json.loads(sys.argv[1])["icon"])' "$META_JSON")"
VERSION="${VERSION:-$META_VERSION}"

export MACOSX_DEPLOYMENT_TARGET="${MACOSX_DEPLOYMENT_TARGET:-13.0}"

if [ "$SKIP_BUILD" -eq 0 ]; then
  echo "Building pure-Rust $APP_NAME for $TARGET..."
  cargo build --release -p mioclip-app --bin MioClip --target "$TARGET"
fi

if [ -f "$REPO_ROOT/target/$TARGET/release/MioClip" ]; then
  BUILT_BIN="$REPO_ROOT/target/$TARGET/release/MioClip"
elif [ -f "$REPO_ROOT/target/release/MioClip" ]; then
  BUILT_BIN="$REPO_ROOT/target/release/MioClip"
else
  echo "Built binary not found for target $TARGET" >&2
  exit 1
fi

mkdir -p "$OUT_DIR"
OUT_ABS="$(cd "$OUT_DIR" && pwd)"
APP_DIR="$OUT_ABS/${APP_NAME}.app"
rm -rf "$APP_DIR"
mkdir -p "$APP_DIR/Contents/MacOS" "$APP_DIR/Contents/Resources/nsh/assets"

cp "$BUILT_BIN" "$APP_DIR/Contents/MacOS/$APP_NAME"
chmod 0755 "$APP_DIR/Contents/MacOS/$APP_NAME"

WORK_DIR="$(mktemp -d)"
cleanup() {
  rm -rf "$WORK_DIR"
}
trap cleanup EXIT

if [ -f "$ICON_PATH" ]; then
  ICONSET="$WORK_DIR/AppIcon.iconset"
  mkdir -p "$ICONSET"
  for sz in 16 32 128 256 512; do
    sz2=$((sz * 2))
    sips -z "$sz" "$sz" "$ICON_PATH" --out "$ICONSET/icon_${sz}x${sz}.png" >/dev/null
    sips -z "$sz2" "$sz2" "$ICON_PATH" --out "$ICONSET/icon_${sz}x${sz}@2x.png" >/dev/null
  done
  iconutil -c icns "$ICONSET" -o "$APP_DIR/Contents/Resources/AppIcon.icns"
else
  echo "Icon file not found at $ICON_PATH" >&2
  exit 1
fi

printf 'APPL????' > "$APP_DIR/Contents/PkgInfo"

python3 - "$APP_DIR" "$VERSION" <<'PY'
import json, os, plistlib, sys

app_dir, version = sys.argv[1], sys.argv[2]
with open("nsh.json", "r", encoding="utf-8") as f:
    meta = json.load(f)

app_name = meta["name"]
plist_data = {
    "CFBundleDevelopmentRegion": "en",
    "CFBundleExecutable": app_name,
    "CFBundleIdentifier": meta["id"],
    "CFBundleName": app_name,
    "CFBundleDisplayName": app_name,
    "CFBundlePackageType": "APPL",
    "CFBundleShortVersionString": version,
    "CFBundleVersion": str(meta.get("build", 1)),
    "CFBundleIconFile": "AppIcon",
    "LSMinimumSystemVersion": "13.0",
    "NSHighResolutionCapable": True,
    "NSSupportsAutomaticGraphicsSwitching": True,
    "NSAppleEventsUsageDescription": "MioClip uses automation to interact with browsers and run AppleScript extensions.",
    "CFBundleLocalizations": ["en", "zh"],
    "CFBundleURLTypes": [
        {
            "CFBundleURLName": meta["id"],
            "CFBundleURLSchemes": meta.get("schemes", ["mioclip"]),
            "CFBundleTypeRole": "Viewer",
        }
    ],
    "CFBundleDocumentTypes": [
        {
            "CFBundleTypeName": "MioClip Extension",
            "CFBundleTypeRole": "Viewer",
            "LSHandlerRank": "Alternate",
            "CFBundleTypeExtensions": ["mioclipextz", "popclipextz"],
        },
        {
            "CFBundleTypeName": "MioClip Rules",
            "CFBundleTypeRole": "Viewer",
            "LSHandlerRank": "Alternate",
            "CFBundleTypeExtensions": ["miocliprules"],
        },
    ],
}

with open(os.path.join(app_dir, "Contents", "Info.plist"), "wb") as f:
    plistlib.dump(plist_data, f)

nsh_dir = os.path.join(app_dir, "Contents", "Resources", "nsh")
app_json = {
    "name": app_name,
    "id": meta["id"],
    "version": version,
    "singleInstance": bool(meta.get("singleInstance", False)),
}
if meta.get("appearance"):
    app_json["appearance"] = meta["appearance"]

with open(os.path.join(nsh_dir, "app.json"), "w", encoding="utf-8") as f:
    json.dump(app_json, f, ensure_ascii=False, separators=(",", ":"))

updater = meta.get("updater") or {}
if updater.get("url") and updater.get("publicKey"):
    feed = {
        "id": meta["id"],
        "version": version,
        "name": app_name,
        "url": updater["url"],
        "source": updater.get("source", "runtime"),
        "publicKey": updater["publicKey"],
        "build": meta.get("build", 1),
    }
    with open(os.path.join(nsh_dir, "assets", "nsh-updater.json"), "w", encoding="utf-8") as f:
        json.dump(feed, f, ensure_ascii=False, separators=(",", ":"))
PY

ARCH_INFO="$(file "$APP_DIR/Contents/MacOS/$APP_NAME")"
echo "Built macOS binary: $ARCH_INFO"
if ! echo "$ARCH_INFO" | grep -q "$FILE_ARCH"; then
  echo "Expected $FILE_ARCH macOS binary at $APP_DIR/Contents/MacOS/$APP_NAME" >&2
  exit 1
fi

python3 - "$APP_DIR" "$APP_NAME" <<'PY'
import os, plistlib, subprocess, sys

app_dir, app_name = sys.argv[1], sys.argv[2]
with open(os.path.join(app_dir, "Contents", "Info.plist"), "rb") as f:
    info = plistlib.load(f)
assert str(info.get("LSMinimumSystemVersion", "")) == "13.0", info.get("LSMinimumSystemVersion")
bin_path = os.path.join(app_dir, "Contents", "MacOS", app_name)
assert os.path.isfile(bin_path) and os.access(bin_path, os.X_OK), f"Missing binary: {bin_path}"

out = subprocess.check_output(["otool", "-l", bin_path], text=True)
rpaths, in_rp = [], False
for line in out.splitlines():
    s = line.strip()
    if s.startswith("cmd "):
        in_rp = (s == "cmd LC_RPATH")
    elif in_rp and s.startswith("path "):
        rpaths.append(s[len("path "):].rsplit(" (offset ", 1)[0])
        in_rp = False
assert len(rpaths) == len(set(rpaths)), f"{app_name} has duplicate LC_RPATH: {rpaths}"
print(f"Verified {app_name}.app (LSMinimumSystemVersion=13.0, zero duplicate LC_RPATH)")
PY

SIGN_IDENTITY="${CODESIGN_IDENTITY:--}"
codesign --force --deep --sign "$SIGN_IDENTITY" "$APP_DIR"
codesign --verify --deep --strict "$APP_DIR"

for req in \
  "$APP_DIR/Contents/Info.plist" \
  "$APP_DIR/Contents/PkgInfo" \
  "$APP_DIR/Contents/Resources/AppIcon.icns" \
  "$APP_DIR/Contents/Resources/nsh/app.json" \
  "$APP_DIR/Contents/Resources/nsh/assets/nsh-updater.json"
do
  if [ ! -f "$req" ]; then
    echo "Missing macOS bundle file: $req" >&2
    exit 1
  fi
done

TAR_PATH="$OUT_ABS/${APP_NAME}-${VERSION}-macos-${ARCH_LABEL}.tar.gz"
rm -f "$TAR_PATH"
COPYFILE_DISABLE=1 tar -C "$OUT_ABS" -czf "$TAR_PATH" "${APP_NAME}.app"
echo "Created updater tarball: $TAR_PATH"

if [ "$SKIP_DMG" -eq 0 ]; then
  DMG_STAGE="$WORK_DIR/dmg-stage"
  mkdir -p "$DMG_STAGE"
  cp -R "$APP_DIR" "$DMG_STAGE/"
  ln -s /Applications "$DMG_STAGE/Applications"
  DMG_PATH="$OUT_ABS/${APP_NAME}-${VERSION}-macos-${DMG_ARCH}.dmg"
  rm -f "$DMG_PATH"
  hdiutil create -volname "$APP_NAME" -srcfolder "$DMG_STAGE" -ov -format ULFO "$DMG_PATH"
  echo "Created DMG installer: $DMG_PATH"
fi

ls -lh "$OUT_ABS"
