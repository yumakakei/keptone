// SPDX-FileCopyrightText: 2026 Yuma Kakei <yumasansansan@gmail.com>
// SPDX-License-Identifier: AGPL-3.0-or-later
//
// This file is part of Keptone. The SPDX lines name its copyright holder and its
// license, in the machine-readable form of the REUSE specification: the GNU
// Affero General Public License, version 3 or any later version
// (LICENSES/AGPL-3.0-or-later.txt).

//! Texts as VST3 has them: in arrays with a 0 after the last character, of bytes for what is ASCII
//! and of UTF-16's units for the rest.

use core::ffi::c_char;

use crate::abi::Char16;

/// The most units of a text of a host's that are read.
const LONGEST: usize = 1 << 16;

/// A text of ASCII in an array, cut where it is longer, 0 in the rest.
pub(crate) fn ascii<const N: usize>(text: &str) -> [c_char; N] {
    let mut room = [0; N];
    for (to, byte) in room.iter_mut().take(N.saturating_sub(1)).zip(text.bytes()) {
        *to = c_char::from_ne_bytes([byte]);
    }
    room
}

/// A text in an array of UTF-16's units, cut between two characters where it is longer, 0 in the
/// rest.
pub(crate) fn units<const N: usize>(text: &str) -> [Char16; N] {
    let mut room = [Char16(0); N];
    let mut from = 0;
    for character in text.chars() {
        let mut pair = [0; 2];
        let given = character.encode_utf16(&mut pair);
        let to = from + given.len();
        if to >= N {
            break;
        }
        for (to, &mut unit) in room[from..to].iter_mut().zip(given) {
            *to = Char16(unit);
        }
        from = to;
    }
    room
}

/// The text at a pointer of a host's, none where it is null or no UTF-16.
///
/// # Safety
///
/// The pointer is null, or one to units of which one is 0, or to [`LONGEST`].
pub(crate) unsafe fn read(text: *const Char16) -> Option<String> {
    if text.is_null() {
        return None;
    }
    let mut units = Vec::new();
    for place in 0..LONGEST {
        // SAFETY: the caller's: no unit before this one is 0.
        let at = unsafe { text.add(place) };
        // SAFETY: as above.
        let Char16(unit) = unsafe { at.read_unaligned() };
        if unit == 0 {
            break;
        }
        units.push(unit);
    }
    String::from_utf16(&units).ok()
}

/// Writes a text into a host's room of 128 units; false where there is none.
///
/// # Safety
///
/// The pointer is null, or to room for 128 units.
pub(crate) unsafe fn write(text: &str, room: *mut Char16) -> bool {
    if room.is_null() {
        return false;
    }
    // SAFETY: the caller's.
    unsafe { room.cast::<[Char16; 128]>().write_unaligned(units(text)) };
    true
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The units of an array up to the first 0.
    fn shown(room: &[Char16]) -> String {
        let units: Vec<u16> = room.iter().map(|unit| unit.0).take_while(|&unit| unit != 0).collect();
        String::from_utf16(&units).expect("whole characters")
    }

    #[test]
    fn a_text_is_cut_between_two_characters() {
        assert_eq!(shown(&units::<4>("音色の名")), "音色の");
        assert_eq!(shown(&units::<5>("音色の名")), "音色の名");
        // A character of two units, for which there is room for one.
        assert_eq!(shown(&units::<3>("a𝄞b")), "a");
        assert_eq!(shown(&units::<4>("a𝄞b")), "a𝄞");
        assert_eq!(shown(&units::<5>("a𝄞b")), "a𝄞b");
        assert_eq!(units::<1>("a"), [Char16(0)]);
        assert_eq!(units::<0>("a"), []);
        let bytes = |text: &str| ascii::<4>(text).map(|byte| byte.to_ne_bytes()[0]);
        assert_eq!([bytes("abcd"), bytes("ab")], [*b"abc\0", *b"ab\0\0"]);
        assert_eq!(ascii::<0>("ab"), []);
    }

    #[test]
    fn a_host_s_text_is_read_to_its_end() {
        let of = |text: &[u16]| {
            let units: Vec<Char16> = text.iter().map(|&unit| Char16(unit)).collect();
            // SAFETY: units of which one is 0, or as many as are read at most.
            unsafe { read(units.as_ptr()) }
        };
        let given: Vec<u16> = "音色 𝄞 7".encode_utf16().chain([0, 65, 66]).collect();
        assert_eq!(of(&given), Some("音色 𝄞 7".to_owned()));
        assert_eq!(of(&[0]), Some(String::new()));
        // Half a pair.
        assert_eq!(of(&[0xd834, 0]), None);
        assert_eq!(of(&vec![97; LONGEST]).map(|text| text.len()), Some(LONGEST));
        // SAFETY: a null pointer.
        assert_eq!(unsafe { read(core::ptr::null()) }, None);
        // SAFETY: a null pointer.
        assert!(!unsafe { write("a", core::ptr::null_mut()) });
    }
}
