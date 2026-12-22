#!/bin/sh
# Builds "LLM Manager.app" from target/release/llm-manager and packs it: target/llm-manager-mac.zip.
# The scripts for Claude Code go into the application, so a new laptop needs no copy of the repository.
set -eu
cd "$(dirname "$0")"
version=$(sed -n 's/^version = "\(.*\)"/\1/p' Cargo.toml | head -1)
app="target/LLM Manager.app"
rm -rf "$app" target/llm-manager-mac.zip target/icon.iconset
mkdir -p "$app/Contents/MacOS" "$app/Contents/Resources/harness" target/icon.iconset
cp target/release/llm-manager "$app/Contents/MacOS/"
for size in 16 32 128 256; do sips -z $size $size ui/icon-mac.png --out "target/icon.iconset/icon_${size}x$size.png" >/dev/null; done
iconutil -c icns target/icon.iconset -o "$app/Contents/Resources/icon.icns"
cp -R ../install.mjs ../package.json ../LICENSE ../harness ../client "$app/Contents/Resources/harness/"
rm -rf "$app/Contents/Resources/harness/harness/test"
cat > "$app/Contents/Info.plist" <<EOF
<?xml version="1.0" encoding="UTF-8"?>
<!DOCTYPE plist PUBLIC "-//Apple//DTD PLIST 1.0//EN" "http://www.apple.com/DTDs/PropertyList-1.0.dtd">
<plist version="1.0"><dict>
  <key>CFBundleIdentifier</key><string>io.github.sergeipleshkov.llm-manager</string>
  <key>CFBundleName</key><string>LLM Manager</string>
  <key>CFBundleExecutable</key><string>llm-manager</string>
  <key>CFBundleIconFile</key><string>icon</string>
  <key>CFBundlePackageType</key><string>APPL</string>
  <key>CFBundleShortVersionString</key><string>$version</string>
  <key>CFBundleVersion</key><string>$version</string>
  <key>LSMinimumSystemVersion</key><string>${MACOSX_DEPLOYMENT_TARGET:-12.0}</string>
  <key>LSUIElement</key><true/>
  <key>NSHighResolutionCapable</key><true/>
</dict></plist>
EOF
# Ad hoc: Apple silicon runs nothing without a signature. There is no Apple developer account behind this program.
codesign --force --sign - "$app"
codesign --verify --strict "$app"
ditto -c -k --keepParent "$app" target/llm-manager-mac.zip
echo "manager/target/llm-manager-mac.zip"
