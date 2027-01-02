// SPDX-FileCopyrightText: 2026-2027 Yuma Kakei <yumasansansan@gmail.com>
// SPDX-License-Identifier: AGPL-3.0-or-later
//
// This file is part of Keptone. The SPDX lines name its copyright holder and its
// license, in the machine-readable form of the REUSE specification: the GNU
// Affero General Public License, version 3 or any later version
// (LICENSES/AGPL-3.0-or-later.txt).

//! What is declared of libwayland-client against its own headers, by a program in C and
//! one in C++ ([`declared`]), and the tables of the protocol's extensions against their
//! descriptions, which the package wayland-protocols has, or Qt a copy of them.
#![cfg(target_os = "linux")]

#[allow(dead_code, reason = "the window calls the functions")]
#[path = "../src/wayland/client.rs"]
mod client;
#[allow(dead_code, unused_imports, unused_macros, reason = "each test takes a part of it")]
#[path = "../../keptone-clap/tests/declared/mod.rs"]
mod declared;

use client::{Argument, Interface, Message};
use std::ffi::CStr;
use std::mem::offset_of;
use std::path::Path;

/// Says that something of the system's is not there, which it is where there is a compositor (ci/display.sh).
fn is_missing(what: &str) {
    assert!(std::env::var_os("KEPTONE_WAYLAND").is_none(), "{what} are missing");
    eprintln!("the system has no {what}: nothing is held against them");
}

#[test]
fn the_declarations_are_the_headers() {
    if !Path::new("/usr/include/wayland-client-core.h").exists() {
        return is_missing("headers of libwayland-client");
    }
    let includes = "#include <stddef.h>\n#include <wayland-client-core.h>\n";
    let program = [
        includes.to_owned(),
        declared::sized::<Message>("struct wl_message"),
        declared::placed("struct wl_message", "name", offset_of!(Message, name)),
        declared::placed("struct wl_message", "signature", offset_of!(Message, signature)),
        declared::placed("struct wl_message", "types", offset_of!(Message, types)),
        declared::sized::<Interface>("struct wl_interface"),
        declared::placed("struct wl_interface", "name", offset_of!(Interface, name)),
        declared::placed("struct wl_interface", "version", offset_of!(Interface, version)),
        declared::placed("struct wl_interface", "method_count", offset_of!(Interface, requests)),
        declared::placed("struct wl_interface", "methods", offset_of!(Interface, request_list)),
        declared::placed("struct wl_interface", "event_count", offset_of!(Interface, events)),
        declared::placed("struct wl_interface", "events", offset_of!(Interface, event_list)),
        declared::sized::<Argument>("union wl_argument"),
        "static_assert(WL_MARSHAL_FLAG_DESTROY == 1);\nint main(void) { return 0; }\n".to_owned(),
    ];
    declared::assert_holds(&program.concat(), None);
    declared::assert_passed(includes, client::Library::PASSED);
}

/// The value of an attribute of an element's, if it has it.
fn attribute<'a>(element: &'a str, name: &str) -> Option<&'a str> {
    let (_, rest) = element.split_once(&format!(" {name}=\""))?;
    rest.split_once('"').map(|(value, _)| value)
}

/// The names and the signatures of an interface's requests and events by a protocol's description, up to a version.
fn described(protocol: &str, interface: &str, version: u32) -> [Vec<(String, String)>; 2] {
    let (_, rest) = protocol
        .split_once(&format!("<interface name=\"{interface}\""))
        .expect("the protocol has the interface");
    let (own, _) = rest.split_once("</interface>").unwrap();
    let mut messages: [Vec<(String, String)>; 2] = Default::default();
    let mut into = None;
    // An element ends at the next one's beginning: no description has either sign.
    for element in own.split('<') {
        let is = |name: &str| {
            element
                .strip_prefix(name)
                .is_some_and(|rest| rest.starts_with(char::is_whitespace))
        };
        if is("request") || is("event") {
            let since: u32 = attribute(element, "since").map_or(1, |since| since.parse().unwrap());
            let digits = if since > 1 { since.to_string() } else { String::new() };
            into = (since <= version).then_some(usize::from(is("event")));
            if let Some(kind) = into {
                messages[kind].push((attribute(element, "name").unwrap().to_owned(), digits));
            }
        } else if let (true, Some(kind)) = (is("arg"), into) {
            let signature = &mut messages[kind].last_mut().unwrap().1;
            if attribute(element, "allow-null") == Some("true") {
                signature.push('?');
            }
            signature.push(match attribute(element, "type").unwrap() {
                "int" => 'i',
                "uint" => 'u',
                "fixed" => 'f',
                "string" => 's',
                "object" => 'o',
                "new_id" => 'n',
                "array" => 'a',
                "fd" => 'h',
                other => panic!("an argument of the type {other}"),
            });
        }
    }
    messages
}

/// The same by a table that the window has.
fn declared_by(count: i32, list: *const Message) -> Vec<(String, String)> {
    (0..usize::try_from(count).unwrap())
        .map(|n| {
            // SAFETY: the table has so many messages, and stays for ever.
            let place = unsafe { list.add(n) };
            // SAFETY: as above.
            let message = unsafe { &*place };
            let text = |text: *const _| {
                // SAFETY: the name and the signature are strings that end.
                unsafe { CStr::from_ptr(text) }.to_str().unwrap().to_owned()
            };
            (text(message.name), text(message.signature))
        })
        .collect()
}

#[test]
fn the_extensions_tables_are_their_descriptions() {
    let files: [(&str, &[&Interface]); 8] = [
        (
            "stable/xdg-shell/xdg-shell.xml",
            &[&client::XDG_WM_BASE, &client::XDG_SURFACE, &client::XDG_TOPLEVEL],
        ),
        (
            "stable/viewporter/viewporter.xml",
            &[&client::WP_VIEWPORTER, &client::WP_VIEWPORT],
        ),
        (
            "staging/fractional-scale/fractional-scale-v1.xml",
            &[&client::WP_FRACTIONAL_SCALE_MANAGER, &client::WP_FRACTIONAL_SCALE],
        ),
        (
            "staging/cursor-shape/cursor-shape-v1.xml",
            &[&client::WP_CURSOR_SHAPE_MANAGER, &client::WP_CURSOR_SHAPE_DEVICE],
        ),
        (
            "unstable/xdg-decoration/xdg-decoration-unstable-v1.xml",
            &[&client::ZXDG_DECORATION_MANAGER, &client::ZXDG_TOPLEVEL_DECORATION],
        ),
        (
            "unstable/xdg-foreign/xdg-foreign-unstable-v2.xml",
            &[&client::ZXDG_IMPORTER, &client::ZXDG_IMPORTED],
        ),
        (
            "staging/xdg-activation/xdg-activation-v1.xml",
            &[&client::XDG_ACTIVATION],
        ),
        (
            "unstable/text-input/text-input-unstable-v3.xml",
            &[&client::ZWP_TEXT_INPUT_MANAGER, &client::ZWP_TEXT_INPUT],
        ),
    ];
    for (file, interfaces) in files {
        // Qt has no folders by how settled a protocol is, but some by their versions.
        let (_, by_name) = file.split_once('/').unwrap();
        let places = [
            format!("/usr/share/wayland-protocols/{file}"),
            format!("/usr/share/qt6/wayland/protocols/{by_name}"),
            format!(
                "/usr/share/qt6/wayland/protocols/{}",
                by_name.replace("text-input/", "text-input/v3/")
            ),
        ];
        let Some(protocol) = places.iter().find_map(|place| std::fs::read_to_string(place).ok()) else {
            return is_missing("descriptions of Wayland's protocols");
        };
        for interface in interfaces {
            // SAFETY: the name is a string that ends.
            let name = unsafe { CStr::from_ptr(interface.name) }.to_str().unwrap();
            let version = u32::try_from(interface.version).unwrap();
            let own = [
                declared_by(interface.requests, interface.request_list),
                declared_by(interface.events, interface.event_list),
            ];
            assert_eq!(own, described(&protocol, name, version), "{name}");
        }
    }
}
