// SPDX-FileCopyrightText: 2026 Yuma Kakei <yumasansansan@gmail.com>
// SPDX-License-Identifier: AGPL-3.0-or-later
//
// This file is part of Keptone. The SPDX lines name its copyright holder and its
// license, in the machine-readable form of the REUSE specification: the GNU
// Affero General Public License, version 3 or any later version
// (LICENSES/AGPL-3.0-or-later.txt).
//! What a user's files of any bytes come to, themes and settings, held to what their readers promise: properties that panic
//! where a promise is broken. The mutation tests of keptone-ui (`any_files.rs`) check them on files made at random, and a
//! fuzz target each of fuzz/libfuzzer, which takes this file by its path, on what libFuzzer makes up: the two check the same.

#![allow(dead_code, unreachable_pub, reason = "each of the fuzz targets takes one of them")]

use keptone_model::json::{self, Object, Value};
use keptone_ui::contrast::contrasts;
use keptone_ui::members::Error;
use keptone_ui::settings::Settings;
use keptone_ui::theme::Theme;

/// Reads a theme's file. It is a theme, all of whose colours and lengths something can be drawn by, and which its own file says once
/// more, with whatever no theme has; or it has something wrong, at a place within it.
pub fn theme(file: &[u8]) {
    let (theme, others) = match Theme::read(file, "own") {
        Ok(read) => read,
        Err(error) => return check(file, &error),
    };
    assert_eq!(theme.ground.0[3].to_bits(), 1.0f32.to_bits());
    for length in theme.radius.into_iter().chain(theme.stroke) {
        assert!((0.0..=f64::MAX).contains(&length), "{length}");
    }
    for contrast in contrasts(&theme) {
        assert!((0.999_999..21.000_01).contains(&contrast.ratio), "{contrast:?}");
    }
    assert!(others.iter().all(|other| other.starts_with('/')), "{others:?}");
    let written = theme.write();
    let (again, told) = Theme::read(written.as_bytes(), "another").expect("what a theme writes is one");
    assert_eq!((&again, &told), (&theme, &others), "{written}");
}

/// Reads the settings' file. It has settings, of which every value that is not theirs is told with its place, and which a file
/// that is made for them has again; or it is none, for a reason at a place within it.
pub fn settings(file: &[u8]) {
    let (settings, wrong) = match Settings::read(file) {
        Ok(read) => read,
        Err(error) => return check(file, &error),
    };
    for error in &wrong {
        check(file, error);
        assert!(error.pointer.starts_with("/ui."), "{error}");
    }
    let default = Settings::default();
    let own = settings.put_into(Object::new().iter(), &default);
    assert_eq!(own.is_empty(), settings == default);
    let own = json::write(&Value::Object(own));
    assert_eq!(
        Settings::read(own.as_bytes()),
        Ok((settings.clone(), Vec::new())),
        "{own}"
    );
    // Put into the file that there is, where nothing is changed, they leave it as it is.
    let text = file.strip_prefix(b"\xef\xbb\xbf").unwrap_or(file);
    let whole = json::parse(text, json::DEFAULT_MAX_DEPTH).expect("what has been read");
    let members = whole.as_object().expect("an object");
    assert_eq!(&settings.put_into(members.iter(), &settings), members);
    // And back to what there is without a file, they leave of it what no setting has, and what was wrong with it.
    let left = default.put_into(members.iter(), &settings);
    let (without, still) = Settings::read(json::write(&Value::Object(left)).as_bytes()).expect("an object");
    assert_eq!((without, still.len()), (default, wrong.len()));
}

/// An error lies on a line of the file, no further than right after its last character, and says something.
fn check(file: &[u8], error: &Error) {
    let text = file.strip_prefix(b"\xef\xbb\xbf").unwrap_or(file);
    let line = text
        .split(|byte| *byte == b'\n')
        .nth(error.line - 1)
        .expect("a line of the file");
    let long = line.iter().filter(|byte| **byte & 0xc0 != 0x80).count();
    assert!((1..=long + 1).contains(&error.column), "{error}: {long}");
    assert!(error.pointer.is_empty() || error.pointer.starts_with('/'), "{error}");
    assert!(!error.message.is_empty() && error.to_string().contains(&error.message));
}
