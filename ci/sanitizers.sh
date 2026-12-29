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
#   it renders and has to be reported;
# - address: AddressSanitizer, with its search for leaks;
# - thread: ThreadSanitizer.
#
# The sanitizers are options that only a nightly rustc takes: the toolchain is
# the one that ci/fuzz.sh pins for the fuzzing, which `setup` installs, as a CI
# runner needs, with the standard library's sources. ThreadSanitizer takes what
# it does not see ordered for a race, and the library that comes with the
# toolchain is not built for it; so the library is built with the tests there, in
# the dev profile, since the release's aborts on a panic, which cargo cannot give
# a standard library that tests unwind through.
set -euo pipefail

toolchain=$(sed -n 's/^toolchain=//p' ci/fuzz.sh)
target=x86_64-unknown-linux-gnu

if [ "${1:-}" = setup ]; then
  rustup toolchain install "$toolchain" --profile minimal --component rust-src --no-self-update
  exit 0
fi

case "$(uname -s)-$(uname -m)" in
  Linux-x86_64) ;;
  *)
    echo "error: the sanitizers' builds are for x86-64 Linux" >&2
    exit 1
    ;;
esac

# The tests, built with these options of rustc's beside those of
# .cargo/config.toml, each a string of TOML with a comma after it, and with
# options of cargo's.
watched() {
  local flags=$1
  shift
  cargo "+$toolchain" --config "target.$target.rustflags=[$flags]" test --locked --no-fail-fast --target "$target" \
    --target-dir target/sanitizers -p keptone-rt -p keptone-host -p keptone-clap -p keptone-vst3 -p keptone-auv2 \
    --test ring --test mailbox --test many --test plugin --test sessions "$@"
}

if [ $# -eq 0 ]; then
  set -- realtime address thread
fi
for sanitizer; do
  echo "== $sanitizer"
  case "$sanitizer" in
    realtime) watched '"-Zsanitizer=realtime", "--cfg", "keptone_rtsan",' --release ;;
    address) watched '"-Zsanitizer=address",' --release ;;
    thread) watched '"-Zsanitizer=thread",' -Zbuild-std ;;
    *)
      echo "error: no sanitizer $sanitizer: realtime, address or thread" >&2
      exit 2
      ;;
  esac
done
