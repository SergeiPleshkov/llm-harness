#!/bin/sh
# Installs or updates LLM Manager on a Mac and opens it. It finds the desktop and sets up the rest by itself:
#   curl -fsSL https://raw.githubusercontent.com/SergeiPleshkov/llm-harness/main/client/install.sh | sh
# LLM_MANAGER_ZIP=<file> installs a local build instead of the latest release.
set -eu
main() {
  [ "$(uname -s)" = Darwin ] || { echo "Это установка для Mac. На Windows см. README." >&2; exit 1; }
  [ "$(uname -m)" = arm64 ] || { echo "Нужен Mac с процессором Apple (M1 или новее)." >&2; exit 1; }
  tmp=$(mktemp -d)
  trap 'rm -rf "$tmp"' EXIT
  zip=${LLM_MANAGER_ZIP:-}
  if [ -z "$zip" ]; then
    zip="$tmp/app.zip"
    echo "Скачиваю LLM Manager…"
    curl -fL --progress-bar -o "$zip" https://github.com/SergeiPleshkov/llm-harness/releases/latest/download/llm-manager-mac.zip
  fi
  ditto -x -k "$zip" "$tmp/new"
  codesign --verify --strict "$tmp/new/LLM Manager.app"
  dir=/Applications
  [ -w "$dir" ] || { dir="$HOME/Applications"; mkdir -p "$dir"; }
  app="$dir/LLM Manager.app"
  if pkill -f "$app/Contents/MacOS/llm-manager"; then sleep 1; fi
  rm -rf "$app"
  mv "$tmp/new/LLM Manager.app" "$app"
  open "$app"
  echo "Готово. Значок LLM Manager появился в строке меню."
}
main
