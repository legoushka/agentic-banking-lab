#!/usr/bin/env bash
set -euo pipefail
cd "$(dirname "$0")"
if [[ "$(wasm-bindgen --version)" != "wasm-bindgen 0.2.129" ]]; then
  echo 'Install wasm-bindgen-cli 0.2.129' >&2
  exit 1
fi
cargo build --release --locked -p studio-web --target wasm32-unknown-unknown
target="$(cargo metadata --no-deps --format-version 1 | python3 -c 'import json,sys; print(json.load(sys.stdin)["target_directory"])')"
fonts="$(cargo metadata --locked --format-version 1 --filter-platform wasm32-unknown-unknown | python3 -c 'import json,sys,pathlib; print(next(pathlib.Path(p["manifest_path"]).parent / "assets" for p in json.load(sys.stdin)["packages"] if p["name"]=="rune-text-fonts"))')"
wasm-bindgen --target web --out-dir dist --out-name app "$target/wasm32-unknown-unknown/release/studio_web.wasm"
cp "$fonts"/web/Inter-*.ttf "$fonts"/*LICENSE* client/index.html dist/
cargo build --release --locked -p studio-server
