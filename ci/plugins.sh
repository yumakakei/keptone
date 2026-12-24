#!/usr/bin/env bash
# SPDX-FileCopyrightText: 2026 Yuma Kakei <yumasansansan@gmail.com>
# SPDX-License-Identifier: AGPL-3.0-or-later
#
# This file is part of Keptone. The SPDX lines name its copyright holder and its
# license, in the machine-readable form of the REUSE specification: the GNU
# Affero General Public License, version 3 or any later version
# (LICENSES/AGPL-3.0-or-later.txt).
#
#   ci/plugins.sh [<clap-validator>]
#
# Builds Keptone's plugins as a user has them, in the release profile, and puts
# each into the form in which hosts look for it on this system, in
# target/plugins/ (docs/DESIGN.md §7, §13.2). The CLAP plugin is Keptone.clap:
# the shared library itself on Linux and on Windows, and on macOS a bundle that
# holds it, signed by no one in particular ("ad hoc"), as macOS asks of whatever
# runs on Apple silicon.
#
# The library may export the entry that hosts look for and nothing else of
# Keptone's, which LLVM's tools tell. Given clap-validator, the plugin has to
# pass every test of it as well.
set -euo pipefail

# As a shared library here alone: whatever else builds the crate, a test, a
# sanitizer's or a fuzzer's build, links it as any other.
cargo rustc --release --locked -p keptone-clap --lib --crate-type cdylib

out=target/plugins
rm -rf "$out"
mkdir -p "$out"
plugin=$out/Keptone.clap

# The names that a library exports, one to a line.
case "$(uname -s)" in
  Linux)
    cp target/release/libkeptone_clap.so "$plugin"
    exported=$(llvm-nm --dynamic --defined-only --format=just-symbols "$plugin")
    entry=clap_entry
    ;;
  Darwin)
    version=$(sed -n 's/^version = "\(.*\)"$/\1/p' Cargo.toml)
    mkdir -p "$plugin/Contents/MacOS"
    cp target/release/libkeptone_clap.dylib "$plugin/Contents/MacOS/Keptone"
    printf 'BNDL????' > "$plugin/Contents/PkgInfo"
    cat > "$plugin/Contents/Info.plist" << PLIST
<?xml version="1.0" encoding="UTF-8"?>
<!DOCTYPE plist PUBLIC "-//Apple//DTD PLIST 1.0//EN" "http://www.apple.com/DTDs/PropertyList-1.0.dtd">
<plist version="1.0">
<dict>
  <key>CFBundleDevelopmentRegion</key><string>en</string>
  <key>CFBundleExecutable</key><string>Keptone</string>
  <key>CFBundleIdentifier</key><string>jp.yumakakei.keptone.clap</string>
  <key>CFBundleInfoDictionaryVersion</key><string>6.0</string>
  <key>CFBundleName</key><string>Keptone</string>
  <key>CFBundlePackageType</key><string>BNDL</string>
  <key>CFBundleShortVersionString</key><string>$version</string>
  <key>CFBundleSignature</key><string>????</string>
  <key>CFBundleVersion</key><string>$version</string>
  <key>LSMinimumSystemVersion</key><string>26.0</string>
</dict>
</plist>
PLIST
    plutil -lint "$plugin/Contents/Info.plist"
    codesign --force --sign - "$plugin"
    codesign --verify --strict "$plugin"
    exported=$(llvm-nm --extern-only --defined-only --format=just-symbols "$plugin/Contents/MacOS/Keptone")
    entry=_clap_entry
    ;;
  MINGW* | MSYS*)
    cp target/release/keptone_clap.dll "$plugin"
    exported=$(llvm-readobj --coff-exports "$plugin" | sed -n 's/^ *Name: \(.*[^[:space:]]\)[[:space:]]*$/\1/p')
    entry=clap_entry
    ;;
  *)
    echo "error: no plugins for $(uname -s)" >&2
    exit 1
    ;;
esac
if [ "$exported" != "$entry" ]; then
  echo "error: $plugin exports, in the place of its entry alone:" >&2
  echo "$exported" >&2
  exit 1
fi
echo "$plugin"

if [ $# -gt 0 ]; then
  "$1" validate "$plugin"
fi
