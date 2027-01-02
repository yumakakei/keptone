#!/usr/bin/env bash
# SPDX-FileCopyrightText: 2026 Yuma Kakei <yumasansansan@gmail.com>
# SPDX-License-Identifier: AGPL-3.0-or-later
#
# This file is part of Keptone. The SPDX lines name its copyright holder and its
# license, in the machine-readable form of the REUSE specification: the GNU
# Affero General Public License, version 3 or any later version
# (LICENSES/AGPL-3.0-or-later.txt).
#
#   ci/plugins.sh [<clap-validator> [<pluginval>]]
#
# Builds Keptone's plugins as a user has them, in the dist profile, and puts
# each into the form in which hosts look for it on this system, in
# target/plugins/ (docs/DESIGN.md §7, §13.2). The CLAP plugin is Keptone.clap:
# the shared library itself on Linux and on Windows, and on macOS a bundle that
# holds it. The VST3 plugin is Keptone.vst3, on every system a directory that
# holds the library in one of the system and its processor. The Audio Unit is
# Keptone.component, a bundle that macOS alone has. The bundles of macOS are
# signed by no one in particular ("ad hoc"), as macOS asks of whatever runs on
# Apple silicon.
#
# Each library may export the functions that hosts look for and nothing else of
# Keptone's, which LLVM's tools tell. Given clap-validator and pluginval, the
# plugins have to pass every test of theirs as well, and the Audio Unit those of
# the system's own validator, auval: for these it is put where the system looks
# for Audio Units, among the user's own, in the place of a Keptone.component that
# lies there. pluginval opens the editor as well, on Linux where there is a
# desktop for it, that of ci/display.sh.
set -euo pipefail

system=$(uname -s)
out=target/plugins
rm -rf "$out"
mkdir -p "$out"

# Whatever opens the editor here has no folder of a user's, so that nothing is read
# or written of whoever runs this (docs/DESIGN.md §7.6).
export KEPTONE_FOLDER=none

# Builds a crate as a shared library, which it is here alone: whatever else builds
# it, a test, a sanitizer's or a fuzzer's build, links it as any other.
build() {  # crate
  cargo rustc --profile dist --locked -p "$1" --lib --crate-type cdylib
}

version=$(sed -n 's/^version = "\(.*\)"$/\1/p' Cargo.toml)

# Puts a crate's library for macOS into a bundle.
bundle() {  # library, bundle, its identifier, and what else its list of properties has
  mkdir -p "$2/Contents/MacOS"
  cp "$1" "$2/Contents/MacOS/Keptone"
  printf 'BNDL????' > "$2/Contents/PkgInfo"
  cat > "$2/Contents/Info.plist" << PLIST
<?xml version="1.0" encoding="UTF-8"?>
<!DOCTYPE plist PUBLIC "-//Apple//DTD PLIST 1.0//EN" "http://www.apple.com/DTDs/PropertyList-1.0.dtd">
<plist version="1.0">
<dict>
  <key>CFBundleDevelopmentRegion</key><string>en</string>
  <key>CFBundleExecutable</key><string>Keptone</string>
  <key>CFBundleIdentifier</key><string>$3</string>
  <key>CFBundleInfoDictionaryVersion</key><string>6.0</string>
  <key>CFBundleName</key><string>Keptone</string>
  <key>CFBundlePackageType</key><string>BNDL</string>
  <key>CFBundleShortVersionString</key><string>$version</string>
  <key>CFBundleSignature</key><string>????</string>
  <key>CFBundleVersion</key><string>$version</string>
  <key>LSMinimumSystemVersion</key><string>27.0</string>${4:-}
</dict>
</plist>
PLIST
  plutil -lint "$2/Contents/Info.plist"
  codesign --force --sign - "$2"
  codesign --verify --strict "$2"
}

# What the system reads of an Audio Unit before it loads it (docs/DESIGN.md §7.6):
# its codes, its maker's name and its own, its version as a number and the function
# that makes an instance.
component_keys() {
  local major minor patch
  IFS=. read -r major minor patch <<< "$version"
  cat << PLIST

  <key>AudioComponents</key>
  <array>
    <dict>
      <key>type</key><string>aumu</string>
      <key>subtype</key><string>Kptn</string>
      <key>manufacturer</key><string>YmKk</string>
      <key>name</key><string>Yuma Kakei: Keptone</string>
      <key>description</key><string>Keptone</string>
      <key>version</key><integer>$((major << 16 | minor << 8 | patch))</integer>
      <key>factoryFunction</key><string>KeptoneFactory</string>
      <key>sandboxSafe</key><true/>
      <key>tags</key>
      <array><string>Synthesizer</string></array>
    </dict>
  </array>
PLIST
}

# Fails where a library exports anything else than these names, and says what.
exports() {  # library, name...
  local library=$1 names exported
  shift
  names=$(printf '%s\n' "$@" | LC_ALL=C sort)
  case "$system" in
    Linux) exported=$(llvm-nm --dynamic --defined-only --format=just-symbols "$library") ;;
    # Each C name with an underscore before it, as macOS has them.
    Darwin) exported=$(llvm-nm --extern-only --defined-only --format=just-symbols "$library" | sed 's/^_//') ;;
    *) exported=$(llvm-readobj --coff-exports "$library" | sed -n 's/^ *Name: \(.*[^[:space:]]\)[[:space:]]*$/\1/p') ;;
  esac
  exported=$(LC_ALL=C sort <<< "$exported")
  if [ "$exported" != "$names" ]; then
    echo "error: $library exports, in the place of" "$@" "alone:" >&2
    echo "$exported" >&2
    exit 1
  fi
}

build keptone-clap
build keptone-vst3
clap=$out/Keptone.clap
vst3=$out/Keptone.vst3
component=$out/Keptone.component
case "$system" in
  Linux)
    library=$vst3/Contents/$(uname -m)-linux/Keptone.so
    mkdir -p "$(dirname "$library")"
    cp target/dist/libkeptone_clap.so "$clap"
    cp target/dist/libkeptone_vst3.so "$library"
    exports "$clap" clap_entry
    exports "$library" GetPluginFactory ModuleEntry ModuleExit
    ;;
  Darwin)
    bundle target/dist/libkeptone_clap.dylib "$clap" jp.yumakakei.keptone.clap
    bundle target/dist/libkeptone_vst3.dylib "$vst3" jp.yumakakei.keptone.vst3
    build keptone-auv2
    bundle target/dist/libkeptone_auv2.dylib "$component" jp.yumakakei.keptone.component "$(component_keys)"
    exports "$clap/Contents/MacOS/Keptone" clap_entry
    exports "$vst3/Contents/MacOS/Keptone" GetPluginFactory bundleEntry bundleExit
    exports "$component/Contents/MacOS/Keptone" KeptoneFactory
    ;;
  MINGW* | MSYS*)
    library=$vst3/Contents/x86_64-win/Keptone.vst3
    mkdir -p "$(dirname "$library")"
    cp target/dist/keptone_clap.dll "$clap"
    cp target/dist/keptone_vst3.dll "$library"
    exports "$clap" clap_entry
    exports "$library" GetPluginFactory InitDll ExitDll
    ;;
  *)
    echo "error: no plugins for $system" >&2
    exit 1
    ;;
esac
ls -d "$out"/*

if [ $# -gt 0 ]; then
  "$1" validate "$clap"
fi
if [ $# -gt 1 ]; then
  options=(--strictness-level 10)
  [ "$system" != Linux ] || [ -n "${KEPTONE_X11:-}" ] || options+=(--skip-gui-tests)
  "$2" validate "${options[@]}" "$vst3"
fi
if [ $# -gt 1 ] && [ "$system" = Darwin ]; then
  installed=$HOME/Library/Audio/Plug-Ins/Components/Keptone.component
  mkdir -p "$(dirname "$installed")"
  rm -rf "$installed"
  cp -R "$component" "$installed"
  # The process that knows which there are is started again as someone asks for one,
  # and may take a while to look.
  killall -9 AudioComponentRegistrar || true
  for _ in {1..15}; do
    if auval -s aumu 2>&1 | grep Kptn > /dev/null; then
      break
    fi
    sleep 2
  done
  auval -strict -v aumu Kptn YmKk
  # Whenever pluginval's host for Audio Units, which is JUCE's, has set a state, it tells itself of every
  # value. It hears of them later, on another thread and as they were then, and takes one that comes late
  # for the parameter's in the place of the one that it has just read. This one test looks where that shows,
  # and fails by chance; keptone-auv2's own ask the same of every parameter.
  "$2" validate --strictness-level 10 --disabled-tests "Discrete parameter state restoration" "$installed"
fi
