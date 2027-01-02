// SPDX-FileCopyrightText: 2027 Yuma Kakei <yumasansansan@gmail.com>
// SPDX-License-Identifier: AGPL-3.0-or-later
//
// This file is part of Keptone. The SPDX lines name its copyright holder and its
// license, in the machine-readable form of the REUSE specification: the GNU
// Affero General Public License, version 3 or any later version
// (LICENSES/AGPL-3.0-or-later.txt).
//! Places in a text as Windows and macOS count them, by its words in UTF-16, and as the editor does, by its signs.

use crate::Composition;

/// What is being written, by its words: with the method's own cursor or what the user is choosing for from one place among
/// those up to another, where the method shows either.
pub fn composition(words: &[u16], at: Option<[usize; 2]>) -> Composition {
    // A half of a sign is one, as it is in the text.
    let signs = |count: usize| char::decode_utf16(words.iter().copied().take(count)).count();
    Composition {
        text: String::from_utf16_lossy(words),
        at: at.map(|[from, to]| signs(from)..signs(to)),
    }
}

#[cfg(test)]
mod tests {
    use super::composition;
    use crate::Composition;

    #[test]
    fn what_is_written_has_its_place_by_signs() {
        // Two words for the second sign.
        let text = "音\u{1f3b9}色";
        let words: Vec<u16> = text.encode_utf16().collect();
        for (at, signs) in [
            (None, None),
            (Some([0, 0]), Some(0..0)),
            (Some([1, 1]), Some(1..1)),
            (Some([3, 3]), Some(2..2)),
            (Some([0, 1]), Some(0..1)),
            (Some([1, 3]), Some(1..2)),
            (Some([1, 4]), Some(1..3)),
            (Some([4, usize::MAX]), Some(3..3)),
            // In the midst of it.
            (Some([2, 2]), Some(2..2)),
        ] {
            let expected = Composition {
                text: text.to_owned(),
                at: signs,
            };
            assert_eq!(composition(&words, at), expected, "{at:?}");
        }
        assert_eq!(composition(&words[..2], None).text, "音\u{fffd}");
    }
}
