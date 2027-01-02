// SPDX-FileCopyrightText: 2026 Yuma Kakei <yumasansansan@gmail.com>
// SPDX-License-Identifier: AGPL-3.0-or-later
//
// This file is part of Keptone. The SPDX lines name its copyright holder and its
// license, in the machine-readable form of the REUSE specification: the GNU
// Affero General Public License, version 3 or any later version
// (LICENSES/AGPL-3.0-or-later.txt).
//! What a user's files have, member by member, as those of themes (docs/UI.md §6b.2) and of settings (docs/DESIGN.md §7.6)
//! have it, and what is wrong with one and where.

use core::fmt;

use keptone_model::json::{self, Object, Value};

/// One of a few, each of which a file has by a name.
pub trait Named: Copy + PartialEq + 'static {
    /// All of them.
    const ALL: &'static [(Self, &'static str)];

    /// The one of a name.
    #[must_use]
    fn of(name: &str) -> Option<Self> {
        Self::ALL.iter().find(|(_, own)| *own == name).map(|(one, _)| *one)
    }

    /// Its name.
    #[must_use]
    fn name(self) -> &'static str {
        Self::ALL
            .iter()
            .find(|(one, _)| *one == self)
            .map_or("", |(_, name)| name)
    }
}

/// What is wrong with a file, and where.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Error {
    /// The line, counted from 1.
    pub line: usize,
    /// The column, counted from 1 in characters.
    pub column: usize,
    /// The member that is wrong as a JSON Pointer \[RFC6901\], as `/colors/accent`; empty for the file itself.
    pub pointer: String,
    /// What is wrong.
    pub message: String,
}

impl fmt::Display for Error {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        let Self {
            line,
            column,
            pointer,
            message,
        } = self;
        if !pointer.is_empty() {
            write!(formatter, "{pointer}: ")?;
        }
        write!(formatter, "{message}, at line {line}, column {column}")
    }
}

impl core::error::Error for Error {}

/// A file that has been read: its text without a byte order mark, and what that is.
#[derive(Debug)]
pub(crate) struct Whole<'a>(&'a [u8], Value);

impl<'a> Whole<'a> {
    /// Reads one, which is an object of the JSON subset that [`keptone_model::json`] reads.
    pub(crate) fn read(file: &'a [u8]) -> Result<Self, Error> {
        let file = file.strip_prefix(b"\xef\xbb\xbf").unwrap_or(file);
        let wrong = |offset: usize, message: &str| {
            let (line, column) = json::line_and_column(file, offset);
            Error {
                line,
                column,
                pointer: String::new(),
                message: message.to_owned(),
            }
        };
        let value = json::parse(file, json::DEFAULT_MAX_DEPTH).map_err(|error| wrong(error.offset, error.message))?;
        if value.as_object().is_none() {
            return Err(wrong(0, "not an object"));
        }
        Ok(Self(file, value))
    }

    /// What it has.
    pub(crate) fn members(&self) -> impl Iterator<Item = (&str, &Value)> {
        self.1.as_object().into_iter().flat_map(Object::iter)
    }

    /// The same, for whoever asks for one by its name.
    pub(crate) fn part(&self) -> Part<'_> {
        Part {
            file: self.0,
            name: "",
            at: 0,
            members: self.1.as_object(),
        }
    }
}

/// An object of a file: the whole of it, or one of those within.
pub(crate) struct Part<'a> {
    file: &'a [u8],
    /// Its name, none for the whole.
    name: &'static str,
    /// Where it begins, and its members, none where the file has no such object.
    at: usize,
    members: Option<&'a Object>,
}

impl<'a> Part<'a> {
    /// Its name, none for the whole.
    pub(crate) const fn name(&self) -> &'static str {
        self.name
    }

    /// What it has, none of it where there is no such object.
    pub(crate) fn members(&self) -> impl Iterator<Item = (&'a str, &'a Value)> {
        self.members.into_iter().flat_map(Object::iter)
    }

    /// What is wrong with a member, where it is or would be.
    pub(crate) fn wrong(&self, name: &str, message: impl Into<String>) -> Error {
        let at = self.members.and_then(|members| members.offset(name)).unwrap_or(self.at);
        let (line, column) = json::line_and_column(self.file, at);
        Error {
            line,
            column,
            pointer: self.pointer(name),
            message: message.into(),
        }
    }

    pub(crate) fn pointer(&self, name: &str) -> String {
        let name = name.replace('~', "~0").replace('/', "~1");
        let within = if self.name.is_empty() { "" } else { "/" };
        format!("{within}{}/{name}", self.name)
    }

    /// The value of a member that has to be of a kind, none where there is no such member.
    pub(crate) fn member<T>(
        &self,
        name: &str,
        kind: &str,
        of: impl Fn(&'a Value) -> Option<T>,
    ) -> Result<Option<T>, Error> {
        let Some(value) = self.members.and_then(|members| members.get(name)) else {
            return Ok(None);
        };
        of(value)
            .map(Some)
            .ok_or_else(|| self.wrong(name, format!("not {kind}")))
    }

    /// Puts the value of a member into its place, which has one already where the theme goes by another.
    pub(crate) fn fill<T>(
        &self,
        (name, place): (&str, &mut T),
        goes_by_another: bool,
        kind: &str,
        of: impl Fn(&'a Value) -> Option<T>,
    ) -> Result<(), Error> {
        match self.member(name, kind, of)? {
            Some(value) => *place = value,
            None if goes_by_another => {}
            None => return Err(self.wrong(name, "is not there, and the theme has no `base` to go by")),
        }
        Ok(())
    }

    /// An object within it.
    pub(crate) fn part(&self, name: &'static str) -> Result<Part<'a>, Error> {
        let members = self.member(name, "an object", Value::as_object)?;
        Ok(Part {
            file: self.file,
            name,
            at: self.members.and_then(|members| members.offset(name)).unwrap_or(self.at),
            members,
        })
    }
}

/// One of a few by its name.
pub(crate) fn one_of<T: Named>(value: &Value) -> Option<T> {
    T::of(value.as_str()?)
}
