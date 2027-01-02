#!/usr/bin/env bash
# SPDX-FileCopyrightText: 2026 Yuma Kakei <yumasansansan@gmail.com>
# SPDX-License-Identifier: AGPL-3.0-or-later
#
# This file is part of Keptone. The SPDX lines name its copyright holder and its
# license, in the machine-readable form of the REUSE specification: the GNU
# Affero General Public License, version 3 or any later version
# (LICENSES/AGPL-3.0-or-later.txt).
#
#   ci/display.sh setup
#   ci/display.sh <command>...
#
# Runs a command, on Linux with a desktop of its own that has no screen, for the
# tests of the editor's windows: Weston, a compositor of Wayland, with Xwayland,
# a server of X11, which goes as the command ends. KEPTONE_X11 names the server
# and KEPTONE_WAYLAND the compositor's socket to the tests, which open windows on
# no other but one of their own: never on the desktop of whoever runs them. Where
# the two are set they take nothing that they need as missing; where they are
# not, such as in the CI's other jobs, they leave out what needs a desktop and
# say so. On other systems the command runs as it is.
#
# KEPTONE_VULKAN says the same of Vulkan, which draws in those windows: by the
# system's graphics processor, or in the CI by Mesa's program that stands for
# one. Khronos' validation layer, where the system has it, then listens to every
# call of the tests and writes down what the specification forbids, of which they
# take nothing.
#
# What runs here has no folder of a user's, but for one that KEPTONE_FOLDER names,
# so that it neither reads nor writes any files of whoever runs it (docs/DESIGN.md
# §7.6).
#
# KEPTONE_RENDERER says what Weston draws by: pixman, by default, on the
# processor, or gl, by which programs that draw on the graphics processor can
# show what they have drawn.
#
# `setup` installs on the CI's Ubuntu what this script and those tests need.
set -euo pipefail

if [[ $# -eq 0 ]]; then
    echo "usage: ci/display.sh setup | <command>..." >&2
    exit 2
fi
if [[ $(uname -s) != Linux ]]; then
    [[ $1 == setup ]] || exec "$@"
    exit 0
fi
if [[ $1 == setup ]]; then
    sudo apt-get update -qq
    sudo apt-get install -y -qq --no-install-recommends weston xwayland \
        libxcb1-dev libxcb-present-dev libxcb-xkb-dev libxcb-xtest0 libwayland-dev wayland-protocols \
        libxkbcommon-dev libxkbcommon-x11-dev \
        mesa-vulkan-drivers libvulkan-dev vulkan-validationlayers
    weston --version
    exit 0
fi

# Its sockets and its log lie in a directory that is this run's alone.
directory=$(mktemp -d)
chmod 700 "$directory"
log=$directory/weston.log
# It is read below, maybe before Weston's own shell has made it.
touch "$log"
XDG_RUNTIME_DIR=$directory weston --no-config --backend=headless --renderer="${KEPTONE_RENDERER:-pixman}" \
    --width=2560 --height=1600 --idle-time=0 --socket=keptone --xwayland > "$log" 2>&1 &
weston=$!
trap 'kill "$weston" 2> /dev/null; wait "$weston" 2> /dev/null || true; rm -rf "$directory"' EXIT
display=
for _ in {1..200}; do
    display=$(sed -n 's/.*xserver listening on display \(:[0-9]*\).*/\1/p' "$log")
    [[ -n $display && -S $directory/keptone ]] && break
    kill -0 "$weston" 2> /dev/null || break
    sleep 0.05
done
if [[ -z $display ]]; then
    echo "error: Weston has started no server of X11:" >&2
    cat "$log" >&2
    exit 1
fi
echo "a desktop without a screen: Weston, with X11 as $display"
if [[ -e /usr/share/vulkan/explicit_layer.d/VkLayer_khronos_validation.json ]]; then
    export VK_INSTANCE_LAYERS=VK_LAYER_KHRONOS_validation VK_LAYER_VALIDATE_SYNC=1
    export VK_LAYER_LOG_FILENAME=$directory/validation.txt
fi
# A plugin's window goes where the environment says, as in a host.
export DISPLAY=$display WAYLAND_DISPLAY=$directory/keptone
export KEPTONE_FOLDER=${KEPTONE_FOLDER:-none}
KEPTONE_X11=$display KEPTONE_WAYLAND=$directory/keptone KEPTONE_VULKAN=1 "$@"
