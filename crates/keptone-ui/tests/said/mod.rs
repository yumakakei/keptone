// SPDX-FileCopyrightText: 2027 Yuma Kakei <yumasansansan@gmail.com>
// SPDX-License-Identifier: AGPL-3.0-or-later
//
// This file is part of Keptone. The SPDX lines name its copyright holder and its
// license, in the machine-readable form of the REUSE specification: the GNU
// Affero General Public License, version 3 or any later version
// (LICENSES/AGPL-3.0-or-later.txt).
//! What is promised of any bytes that a session's bus might say (`keptone_platform::bus`), as an assertion that fails where a
//! promise is broken. The mutation tests (`any_said.rs`) check it on bytes made at random, and the fuzz target `bus` of
//! fuzz/libfuzzer, which takes this file by its path, on what libFuzzer makes up: the two check the same.

#![allow(unreachable_pub, reason = "the fuzz target takes it")]

use keptone_platform::Composition;
use keptone_platform::bus::{Said, Talk, Whole, read};

/// Reads bytes as messages, one after another, and hears them as what a bus says, all at once and piece by piece. The first
/// byte says how long the pieces are.
pub fn bus(input: &[u8]) {
    let Some((long, said)) = input.split_first() else {
        return;
    };
    let mut rest = said;
    while let Whole::Message(count, own) = read(rest) {
        assert!((16..=rest.len()).contains(&count), "{count} of {}", rest.len());
        // It is whole by itself, whatever comes after it, and not before its last byte.
        assert_eq!(read(&rest[..count]), Whole::Message(count, own.clone()));
        assert_eq!(read(&rest[..count - 1]), Whole::Part);
        assert!(!matches!(own, Said::Dark(_, None)) || rest[1] == 4);
        if let Said::Composed(Composition { text, at }, _) = own {
            let (signs, at) = (text.chars().count(), at.unwrap_or_default());
            assert!(at.start <= at.end && at.end <= signs, "{text:?} {at:?}");
        }
        rest = &rest[count..];
    }
    let (mut whole, mut parts) = ((Talk::default(), Vec::new()), (Talk::default(), Vec::new()));
    let is_one = whole.0.hear(said, &mut whole.1);
    let mut every = said.chunks(1 + usize::from(*long));
    // Once it has said something that nobody can read, it is heard no more.
    let is_the_same = every.all(|part| parts.0.hear(part, &mut parts.1));
    assert_eq!((is_the_same, parts.1), (is_one, whole.1));
}
