#!/bin/sh
# Construit « dist/Generate My Town.app » (macOS, non signé).
set -eu
cd "$(dirname "$0")/.."
cargo build --release -p gmt-app -p gmt-mcp
app="dist/Generate My Town.app/Contents"
rm -rf "dist/Generate My Town.app"
mkdir -p "$app/MacOS" "$app/Resources"
cp target/release/gmt-app target/release/gmt-mcp "$app/MacOS/"
cp crates/gmt-app/src/character.LICENSE.txt LICENSES-DATA.md "$app/Resources/"
cat > "$app/Info.plist" <<'PLIST'
<?xml version="1.0" encoding="UTF-8"?>
<!DOCTYPE plist PUBLIC "-//Apple//DTD PLIST 1.0//EN" "http://www.apple.com/DTDs/PropertyList-1.0.dtd">
<plist version="1.0"><dict>
  <key>CFBundleName</key><string>Generate My Town</string>
  <key>CFBundleIdentifier</key><string>local.generatemytown</string>
  <key>CFBundleExecutable</key><string>gmt-app</string>
  <key>CFBundlePackageType</key><string>APPL</string>
  <key>CFBundleShortVersionString</key><string>0.1.0</string>
  <key>NSHighResolutionCapable</key><true/>
</dict></plist>
PLIST
echo "OK : dist/Generate My Town.app"
