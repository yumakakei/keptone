#!/usr/bin/env bash
# SPDX-FileCopyrightText: 2026 Yuma Kakei <yumasansansan@gmail.com>
# SPDX-License-Identifier: AGPL-3.0-or-later
#
# This file is part of Keptone. The SPDX lines name its copyright holder and its
# license, in the machine-readable form of the REUSE specification: the GNU
# Affero General Public License, version 3 or any later version
# (LICENSES/AGPL-3.0-or-later.txt).
#
#   ci/sanitizers.sh setup
#   ci/sanitizers.sh [realtime | address | thread]...
#
# Runs the tests that drive the plugins through their binary interfaces as a host
# does (tests/plugin.rs and tests/sessions.rs of keptone-clap, of keptone-vst3 and
# of keptone-auv2: each kind of event, and sessions drawn at random on one thread
# and on several at once), and those of what goes between the threads
# (keptone-host's plugin.rs, keptone-rt's ring.rs, many.rs and mailbox.rs), under
# LLVM's sanitizers, each in a build of its own, on Linux for x86-64
# (docs/DESIGN.md §9.2, §13.2); all of them where none is named:
#
# - realtime: RealtimeSanitizer, which stops a test where a function of the
#   audio thread allocates, locks or calls the system. The build sets the
#   configuration `keptone_rtsan`, which marks those functions (src/lib.rs of
#   the three crates). One of each plugin's tests is a canary that allocates as
#   it renders and has to be reported. This build alone has an editor as well,
#   which a user drives in any way meanwhile (keptone-clap's driven.rs), on the
#   desktop without a screen that ci/display.sh gives it, or not at all without
#   one;
# - address: AddressSanitizer, with its search for leaks;
# - thread: ThreadSanitizer.
#
# The stable toolchain has a platform for each of the last two, Linux for x86-64
# with the sanitizer in whatever is built for it, the standard library among it,
# in which ThreadSanitizer has to see what orders the threads: `setup` installs
# both, as a CI runner needs. RealtimeSanitizer is an option of rustc's, and what
# marks a function for it an attribute, that are unstable still: for that build
# alone RUSTC_BOOTSTRAP has the stable rustc take them, as it takes them when it
# compiles itself.
set -euo pipefail

linux=x86_64-unknown-linux-gnu

if [ "${1:-}" = setup ]; then
  rustup target add "${linux}asan" "${linux}tsan"
  exit 0
fi

case "$(uname -s)-$(uname -m)" in
  Linux-x86_64) ;;
  *)
    echo "error: the sanitizers' builds are for x86-64 Linux" >&2
    exit 1
    ;;
esac

# The tests, built for a platform, with options of cargo's.
watched() {
  local platform=$1
  shift
  cargo test --release --locked --no-fail-fast --target "$platform" --target-dir target/sanitizers \
    -p keptone-rt -p keptone-host -p keptone-clap -p keptone-vst3 -p keptone-auv2 \
    --test ring --test mailbox --test many --test plugin --test sessions "$@"
}

if [ $# -eq 0 ]; then
  set -- realtime address thread
fi
for sanitizer; do
  echo "== $sanitizer"
  case "$sanitizer" in
    realtime)
      RUSTC_BOOTSTRAP=1 watched "$linux" --test driven \
        --config "target.$linux.rustflags=['-Zsanitizer=realtime', '--cfg', 'keptone_rtsan']"
      ;;
    address) watched "${linux}asan" ;;
    thread) watched "${linux}tsan" ;;
    *)
      echo "error: no sanitizer $sanitizer: realtime, address or thread" >&2
      exit 2
      ;;
  esac
done
