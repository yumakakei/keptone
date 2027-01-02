// SPDX-FileCopyrightText: 2026 Yuma Kakei <yumasansansan@gmail.com>
// SPDX-License-Identifier: AGPL-3.0-or-later
//
// This file is part of Keptone. The SPDX lines name its copyright holder and its
// license, in the machine-readable form of the REUSE specification: the GNU
// Affero General Public License, version 3 or any later version
// (LICENSES/AGPL-3.0-or-later.txt).

//! What the editor says, in each of its languages (docs/UI.md §7). English stands in the code where it is said; for every
//! other language a table says what stands in its place.

mod japanese;

/// A language that the editor speaks.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub enum Language {
    /// English.
    #[default]
    English,
    /// Japanese.
    Japanese,
}

impl Language {
    /// Every one.
    pub const ALL: [Self; 2] = [Self::English, Self::Japanese];

    /// The first that it speaks of those that a user would rather have, by tags such as `ja`, `ja-JP` or `ja_JP.UTF-8`:
    /// English where it speaks none of them.
    #[must_use]
    pub fn of(tags: &[String]) -> Self {
        let own = |tag: &String| match tag.split(['-', '_', '.', '@']).next()?.to_ascii_lowercase().as_str() {
            "en" => Some(Self::English),
            "ja" => Some(Self::Japanese),
            _ => None,
        };
        tags.iter().find_map(own).unwrap_or_default()
    }

    /// What it says for some English words, where the editor has these.
    #[must_use]
    pub fn find(self, english: &str) -> Option<&'static str> {
        let words = match self {
            Self::English => return None,
            Self::Japanese => japanese::WORDS,
        };
        let place = words.binary_search_by(|(own, _)| (*own).cmp(english)).ok()?;
        Some(words[place].1)
    }

    /// What it says for some words of the editor's own.
    #[must_use]
    pub fn say(self, english: &'static str) -> &'static str {
        let is_the_same = self == Self::English || !english.contains(char::is_alphabetic);
        self.find(english).unwrap_or_else(|| {
            debug_assert!(is_the_same, "{self:?} has nothing for {english:?}");
            english
        })
    }

    /// The same with something in the place of each `{1}`, `{2}` and so on.
    #[must_use]
    pub fn with(self, english: &'static str, own: &[&str]) -> String {
        let (mut text, mut rest) = (String::new(), self.say(english));
        while let Some((before, after)) = rest.split_once('{') {
            let (number, more) = after.split_once('}').unwrap_or((after, ""));
            let place = number.parse::<usize>().ok().and_then(|number| number.checked_sub(1));
            text.push_str(before);
            text.push_str(place.and_then(|place| own.get(place)).copied().unwrap_or_default());
            rest = more;
        }
        text + rest
    }

    /// The same of words that may be somebody else's, which stay as they are.
    #[must_use]
    pub fn known(self, words: String) -> String {
        self.find(&words).map_or(words, str::to_owned)
    }

    /// Several names one after another.
    #[must_use]
    pub fn list(self, names: &[String]) -> String {
        names.join(match self {
            Self::English => ", ",
            Self::Japanese => "\u{ff0c}",
        })
    }
}

#[cfg(test)]
mod tests {
    use super::{Language, japanese};
    use std::collections::BTreeSet;

    /// Which numbers stand in some words, for something to stand in their places.
    fn numbers(words: &str) -> BTreeSet<&str> {
        words
            .split('{')
            .skip(1)
            .filter_map(|own| Some(own.split_once('}')?.0))
            .collect()
    }

    #[test]
    fn every_text_has_one_in_its_place() {
        for pair in japanese::WORDS.windows(2) {
            assert!(pair[0].0 < pair[1].0, "{pair:?}");
        }
        for (english, own) in japanese::WORDS {
            assert_eq!(numbers(english), numbers(own), "{english}");
            assert!(!own.is_empty() && own.trim() == *own, "{english}");
            // A sentence is one in both, and what is a name is one.
            let ends = [
                english.ends_with('.') && english.contains(' '),
                own.ends_with('\u{ff0e}'),
            ];
            assert!(ends[0] == ends[1] || *english == "Pitch sens.", "{english}");
            assert_eq!(Language::Japanese.say(english), *own);
            assert_eq!(Language::English.say(english), *english);
        }
    }

    #[test]
    fn a_language_is_the_first_that_there_is_of_those_that_a_user_would_have() {
        for (tags, language) in [
            (&[][..], Language::English),
            (&["ja"], Language::Japanese),
            (&["ja_JP.UTF-8"], Language::Japanese),
            (&["JA-jp", "en"], Language::Japanese),
            (&["de-DE", "ja@hira"], Language::Japanese),
            (&["en-GB", "ja"], Language::English),
            (&["de", "fr"], Language::English),
            (&["", "jam_JM"], Language::English),
        ] {
            let tags: Vec<String> = tags.iter().map(|tag| (*tag).to_owned()).collect();
            assert_eq!(Language::of(&tags), language, "{tags:?}");
        }
    }

    #[test]
    fn something_stands_in_the_place_of_its_number() {
        let english = "{1} against operator {2}";
        assert_eq!(
            Language::English.with(english, &["3 : 2", "4"]),
            "3 : 2 against operator 4"
        );
        assert_eq!(
            Language::Japanese.with(english, &["3 : 2", "4"]),
            "オペレーター 4 に対して 3 : 2"
        );
        // What stands there is nobody's place itself, and nothing where there is nothing.
        assert_eq!(Language::English.with(english, &["{2}"]), "{2} against operator ");
        assert_eq!(Language::English.with("was {1}", &["{"]), "was {");
        let names = ["1", "2"].map(str::to_owned);
        assert_eq!(Language::ALL.map(|own| own.list(&names)), ["1, 2", "1\u{ff0c}2"]);
        // Somebody else's words stay as they are.
        assert_eq!(Language::Japanese.known("BRASS   1 ".to_owned()), "BRASS   1 ");
        assert_eq!(
            Language::ALL.map(|own| own.known("silent".to_owned())),
            ["silent", "無音"]
        );
    }

    #[test]
    #[cfg_attr(debug_assertions, should_panic(expected = "Japanese has nothing for"))]
    fn what_has_nothing_in_its_place_is_found_by_the_tests() {
        assert_eq!(Language::Japanese.say("\u{2212}"), "\u{2212}");
        assert_eq!(Language::Japanese.say("Nobody says this"), "Nobody says this");
    }
}
