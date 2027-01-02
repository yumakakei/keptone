#!/usr/bin/env bash
# SPDX-FileCopyrightText: 2026 Yuma Kakei <yumasansansan@gmail.com>
# SPDX-License-Identifier: AGPL-3.0-or-later
#
# This file is part of Keptone. The SPDX lines name its copyright holder and its
# license, in the machine-readable form of the REUSE specification: the GNU
# Affero General Public License, version 3 or any later version
# (LICENSES/AGPL-3.0-or-later.txt). It follows kiral's ci/setup.sh, and through
# it JPEG-Unround's and ADLplug-Next's, by the same author.
#
#   ci/setup.sh [validators | emulator]
#
# Sets up a GitHub Actions runner to build and test Keptone: Clang, LLD and the
# LLVM tools of one pinned version, first on PATH for the later steps, and the
# latest stable Rust; and on PATH as well, where they are asked for, the
# validators of the plugins, clap-validator and pluginval, each from the archives
# of a pinned release, checked by their SHA-256; or, on Linux, Intel's Software
# Development Emulator, whose program KEPTONE_SDE names, from the archive of a
# pinned release, checked by the SHA-512 that Intel gives with it. Clang is the
# linker driver and LLD the linker on every system (.cargo/config.toml), and
# Clang compiles the C of the tests. The runner images carry an older LLVM, or
# none, so the toolchain is fetched every time:
#   - Windows and macOS: LLVM's release archives, checked by their SHA-256.
#   - Ubuntu: the packages of apt.llvm.org, whose signing key is checked by its
#     fingerprint. What apt.llvm.org offers for a release is a snapshot of its
#     branch, rebuilt often, so its version can run ahead of the archives'.
# On macOS, SDKROOT names the SDK for whatever runs Clang as a linker (cargo). The
# .tbd files of the macOS 27 SDK name a target, arm64e.x1, that ld64.lld reads
# from 23.1.3 on: an older LLD links nothing against that SDK.
#
# On Linux and Windows the build of keptone-render needs the DirectX Shader
# Compiler as well, which KEPTONE_DXC names, from the archives of a pinned release,
# checked by their SHA-256.
#
# To move to another version of any of them, change the values below; each pin is
# the latest release at the time it is set: LLVM's the latest with an archive for
# the system, which not every release has, and pluginval's a preliminary one, since
# the stable one before it does not hold Steinberg's validator for VST3. GitHub
# lists the SHA-256 of release archives as the asset's digest, and Intel the
# SHA-512 on the emulator's download page.
set -euo pipefail

llvm_major=23
windows_release=23.1.7
windows_archive=clang+llvm-$windows_release-x86_64-pc-windows-msvc.tar.zst
windows_sha256=525654af41500b4ead89a02f1657d23fc1351ffb3950a936155fd19bf77c5322
macos_release=23.1.5
macos_archive=LLVM-$macos_release-macOS-ARM64.tar.zst
macos_sha256=503de30ef90311e0b143623801b19af2250adac6d69faed65ad0051170202e3b
apt_key_fingerprint=6084F3CF814B57C1CF12EFD515CF4D18AF4F7421

shaders_release=v1.10.2611
shaders_linux_archive=linux_dxc_2026_11_25.x86_x64.tar.gz
shaders_linux_sha256=71ee050836a94a9086dd8dfae37c7aa82e7bec55743f4601c3c38d6fb648f005
shaders_windows_archive=dxc_2026_11_26.zip
shaders_windows_sha256=c3a3a2ae487b80907671eb2b141749a875fe316f50de228d1bf20eb96374f113

validator_release=0.4.1
validator_build=127-g152b982
validator_linux_sha256=49edadcfb407ea0dd946ce418300e853fbd2660fa4b0d00e4f19ff8eef24ad90
validator_windows_sha256=d935c3af0a45c3911ea2e900f4aa5d6709dac82bb485f0c4ce28648ab2cd0c10
validator_macos_sha256=bbec8cd7d18274e549d5d8c12ece3cec54be966129388dd2e742b9957f2ba9f1

pluginval_release=v2.0.0-beta3
pluginval_linux_sha256=2e23d311c8c2664457b11be8f6cf4ed29cfdc08765c71c43934a1ed3360f118f
pluginval_windows_sha256=da158e918b60430c6a5223cd99cc2e746bda604e583258c400898caf4e95c523
pluginval_macos_sha256=d13c260110e9a1d375e9130e79d20439dcdc9f7d0cfcad74a29197dd78d84ac3

emulator_archive=sde-external-10.17.0-2026-12-02-lin.tar.xz
emulator_page=934942
emulator_sha512=9c6d0d012648cb50eadb63d9fcb5813ae0d5dd253ac86201618e88742dfe5a30d6d184c8255243cb8a2047d6c36c772f40aa6fca5676c2858c30ef6b667cda43

# Pipelines below are written so that no command stops reading early: with
# pipefail, a writer killed by SIGPIPE would fail the script.

# Fetches a file and checks it by its SHA-256 or, where that is given, its SHA-512,
# whose hexadecimal digits are twice as many.
download() {  # url file digest
  curl --fail --location --silent --show-error --retry 3 --retry-all-errors --output "$2" "$1"
  local bits=$((${#3} * 4)) actual
  if command -v "sha${bits}sum" > /dev/null; then
    actual=$("sha${bits}sum" "$2")
  else
    actual=$(shasum -a "$bits" "$2")
  fi
  actual=${actual%% *}
  if [ "$actual" != "$3" ]; then
    echo "error: $2 has SHA-$bits $actual, expected $3" >&2
    exit 1
  fi
}

release_url() {  # release archive
  local name=${2//+/%2B}
  echo "https://github.com/llvm/llvm-project/releases/download/llvmorg-$1/$name"
}

# Extracts a release archive, leaving out the static libraries at the top of
# lib/, which are for programs built on LLVM. The compiler runtime lies deeper,
# in lib/clang/. LLVM compresses the archives with a window of 1 GiB, which zstd
# decompresses only when told it may (--long=30).
extract() {  # archive directory tar static-library-suffix
  mkdir -p "$2"
  zstd --decompress --long=30 --stdout "$1" |
    "$3" -x -f - -C "$2" --strip-components 1 --no-wildcards-match-slash --exclude "*/lib/*$4"
  rm -f "$1"
}

setup_linux() {
  local key=$RUNNER_TEMP/apt.llvm.org.asc
  local keyring=/usr/share/keyrings/apt.llvm.org.gpg
  curl --fail --location --silent --show-error --retry 3 --retry-all-errors --output "$key" \
    https://apt.llvm.org/llvm-snapshot.gpg.key
  local fingerprint
  fingerprint=$(gpg --show-keys --with-colons "$key" | awk -F : '$1 == "fpr" && !found { print $10; found = 1 }')
  if [ "$fingerprint" != "$apt_key_fingerprint" ]; then
    echo "error: the apt.llvm.org key has fingerprint $fingerprint, expected $apt_key_fingerprint" >&2
    exit 1
  fi
  gpg --dearmor < "$key" | sudo tee "$keyring" > /dev/null
  local codename
  codename=$(. /etc/os-release && echo "$VERSION_CODENAME")
  echo "deb [signed-by=$keyring] https://apt.llvm.org/$codename/ llvm-toolchain-$codename-$llvm_major main" |
    sudo tee /etc/apt/sources.list.d/apt.llvm.org.list > /dev/null
  sudo apt-get update -qq
  sudo apt-get install -y -qq --no-install-recommends "clang-$llvm_major" "lld-$llvm_major" "llvm-$llvm_major"
  llvm_bin=/usr/lib/llvm-$llvm_major/bin
}

setup_windows() {
  local temp
  temp=$(cygpath --unix "$RUNNER_TEMP")
  download "$(release_url "$windows_release" "$windows_archive")" "$temp/$windows_archive" "$windows_sha256"
  extract "$temp/$windows_archive" "$temp/llvm" tar .lib
  llvm_bin=$temp/llvm/bin
}

setup_macos() {
  download "$(release_url "$macos_release" "$macos_archive")" "$RUNNER_TEMP/$macos_archive" "$macos_sha256"
  extract "$RUNNER_TEMP/$macos_archive" "$RUNNER_TEMP/llvm" gtar .a
  rm -rf "$RUNNER_TEMP/llvm/include/c++"
  llvm_bin=$RUNNER_TEMP/llvm/bin
  echo "SDKROOT=$(xcrun --show-sdk-path)" >> "$GITHUB_ENV"
}

# Extracts a zip into a directory that is there: on Windows with the system's own
# tar, which is libarchive's and reads one, since not every release of Git for
# Windows, whose tools the runner has beside it, comes with unzip.
extract_zip() {  # archive directory
  if [ "$RUNNER_OS" = Windows ]; then
    "$(cygpath --sysdir)/tar.exe" -x -f "$(cygpath --windows "$1")" -C "$(cygpath --windows "$2")"
  else
    unzip -q -d "$2" "$1"
  fi
}

# Fetches the DirectX Shader Compiler's release, with the libraries beside it that
# its program takes.
setup_shaders() {  # archive sha256
  local temp=$RUNNER_TEMP
  if [ "$RUNNER_OS" = Windows ]; then
    temp=$(cygpath --unix "$temp")
  fi
  local archive=$temp/$1
  local program=$temp/dxc/bin/dxc
  download "https://github.com/microsoft/DirectXShaderCompiler/releases/download/$shaders_release/$1" \
    "$archive" "$2"
  mkdir -p "$temp/dxc"
  if [ "$RUNNER_OS" = Windows ]; then
    extract_zip "$archive" "$temp/dxc"
    program=$(cygpath --windows "$temp/dxc/bin/x64/dxc.exe")
  else
    tar -x -z -f "$archive" -C "$temp/dxc"
  fi
  rm -f "$archive"
  "$program" --version
  echo "KEPTONE_DXC=$program" >> "$GITHUB_ENV"
}

# Fetches clap-validator's release for a system: a zip, which holds the program
# itself on Windows, and elsewhere an archive of tar's with it.
setup_validator() {  # system sha256
  local archive=clap-validator-$validator_release-$validator_build-$1.zip
  local temp=$RUNNER_TEMP
  if [ "$RUNNER_OS" = Windows ]; then
    temp=$(cygpath --unix "$temp")
  fi
  validator_bin=$temp/clap-validator
  mkdir -p "$validator_bin"
  download "https://github.com/free-audio/clap-validator/releases/download/$validator_release/$archive" \
    "$temp/$archive" "$2"
  extract_zip "$temp/$archive" "$validator_bin"
  rm -f "$temp/$archive"
  local inner
  for inner in "$validator_bin"/*.tar.gz; do
    if [ -e "$inner" ]; then
      tar -x -z -f "$inner" -C "$validator_bin"
    fi
  done
  # On macOS it lies in a directory of the archive's.
  if [ -d "$validator_bin/binaries" ]; then
    validator_bin=$validator_bin/binaries
  fi
  "$validator_bin/clap-validator" --version
}

# Fetches pluginval's release for a system: a zip with the program, which on macOS
# lies in an application's bundle. On Linux it needs three libraries of the
# system's.
setup_pluginval() {  # system sha256
  local archive=pluginval_$1.zip
  local temp=$RUNNER_TEMP
  if [ "$RUNNER_OS" = Windows ]; then
    temp=$(cygpath --unix "$temp")
  fi
  pluginval_bin=$temp/pluginval
  mkdir -p "$pluginval_bin"
  download "https://github.com/Tracktion/pluginval/releases/download/$pluginval_release/$archive" \
    "$temp/$archive" "$2"
  extract_zip "$temp/$archive" "$pluginval_bin"
  rm -f "$temp/$archive"
  case "$RUNNER_OS" in
    Linux) sudo apt-get install -y -qq --no-install-recommends libasound2t64 libfontconfig1 libfreetype6 ;;
    macOS) pluginval_bin=$pluginval_bin/pluginval.app/Contents/MacOS ;;
  esac
  "$pluginval_bin/pluginval" --version
}

# Fetches Intel's emulator. It traces the programs that it runs, which Ubuntu lets
# only a parent of theirs do unless told otherwise.
setup_emulator() {
  local archive=$RUNNER_TEMP/$emulator_archive
  local directory=$RUNNER_TEMP/emulator
  download "https://downloadmirror.intel.com/$emulator_page/$emulator_archive" "$archive" "$emulator_sha512"
  mkdir -p "$directory"
  tar -x -J -f "$archive" -C "$directory" --strip-components 1
  rm -f "$archive"
  echo 0 | sudo tee /proc/sys/kernel/yama/ptrace_scope > /dev/null
  echo "KEPTONE_SDE=$directory/sde64" >> "$GITHUB_ENV"
  "$directory/sde64" -version
}

llvm_bin=
validator_bin=
pluginval_bin=
case "${RUNNER_OS:-}" in
  Linux)
    setup_linux
    setup_shaders "$shaders_linux_archive" "$shaders_linux_sha256"
    ;;
  Windows)
    setup_windows
    setup_shaders "$shaders_windows_archive" "$shaders_windows_sha256"
    ;;
  macOS) setup_macos ;;
  *) echo "error: unsupported runner '${RUNNER_OS:-}'" >&2; exit 1 ;;
esac

version=$("$llvm_bin/clang" --version)
version=${version%%$'\n'*}
echo "$version"
case "$version" in
  *"clang version $llvm_major."*) ;;
  *) echo "error: expected Clang $llvm_major" >&2; exit 1 ;;
esac
case "${1:-}-$RUNNER_OS" in
  -*) ;;
  validators-Linux)
    setup_validator ubuntu-22.04 "$validator_linux_sha256"
    setup_pluginval Linux "$pluginval_linux_sha256"
    ;;
  validators-Windows)
    setup_validator windows "$validator_windows_sha256"
    setup_pluginval Windows "$pluginval_windows_sha256"
    ;;
  validators-macOS)
    setup_validator macos-universal "$validator_macos_sha256"
    setup_pluginval macOS "$pluginval_macos_sha256"
    ;;
  emulator-Linux) setup_emulator ;;
  *) echo "error: there is no $1 to set up on $RUNNER_OS" >&2; exit 1 ;;
esac
# Rust: the latest stable, which rust-toolchain.toml names. A runner's rustup
# holds the stable of its image, which "stable" would take as it is, older than
# the latest; updated here, every run builds with the latest, as a developer's
# does after rustup update.
rustup update stable --no-self-update
rustc --version
echo "== the processor of this runner"
case "$RUNNER_OS" in
  macOS) sysctl -n machdep.cpu.brand_string ;;
  *) grep -m 1 '^model name' /proc/cpuinfo || true ;;
esac

# The runner puts each line before the ones before it, so that LLVM's comes first.
for directory in "$pluginval_bin" "$validator_bin" "$llvm_bin"; do
  if [ -z "$directory" ]; then
    continue
  elif [ "$RUNNER_OS" = Windows ]; then
    cygpath --windows "$directory"
  else
    echo "$directory"
  fi
done >> "$GITHUB_PATH"
echo "KEPTONE_LLVM_MAJOR=$llvm_major" >> "$GITHUB_ENV"
