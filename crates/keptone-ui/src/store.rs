// SPDX-FileCopyrightText: 2026-2027 Yuma Kakei <yumasansansan@gmail.com>
// SPDX-License-Identifier: AGPL-3.0-or-later
//
// This file is part of Keptone. The SPDX lines name its copyright holder and its
// license, in the machine-readable form of the REUSE specification: the GNU
// Affero General Public License, version 3 or any later version
// (LICENSES/AGPL-3.0-or-later.txt).
//! The files that a user has for every editor (docs/DESIGN.md §7.6): what is set, and themes of the user's own.
//!
//! The thread that draws reads them as an editor opens, and writes the settings as one of them is changed. A file is written
//! beside the one that there is, whose place it takes once it is whole, so that whoever reads it meanwhile has the one or the
//! other. What others have written since stays, but for the settings that are changed.

use std::fs::{self, File, OpenOptions};
use std::io::{self, Write as _};
use std::path::{Path, PathBuf};

use keptone_model::json::{self, Value};

use crate::contrast::{Contrast, contrasts};
use crate::members::{Error, Named as _, Whole};
use crate::settings::Settings;
use crate::theme::{Theme, Variant};
use crate::words::Language;

#[cfg_attr(target_os = "macos", path = "store/macos.rs")]
#[cfg_attr(windows, path = "store/windows.rs")]
#[cfg_attr(not(any(windows, target_os = "macos")), path = "store/xdg.rs")]
mod system;

/// The variable of the environment that has the folder in the place of the system's, or none where it has no absolute path.
const FOLDER: &str = "KEPTONE_FOLDER";

/// The names of the settings' file, of that by which a file goes that is none, and of the themes' folder.
pub(crate) const SETTINGS: &str = "settings.json";
const BROKEN: &str = "settings.broken.json";
pub(crate) const THEMES: &str = "themes";

/// What the name of a theme's file ends with.
const THEME: &str = "keptone-theme";

/// The folder of the user's files, where there is one.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Store(Option<PathBuf>);

/// What the desktop says for every program, by which those settings go that a user leaves to it.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct Desktop {
    /// The language in which it speaks, of those that an editor has.
    pub language: Language,
    /// Whether everything is to be dark or light, none where it says neither.
    pub variant: Option<Variant>,
}

/// What every editor of a process is drawn by.
#[derive(Debug, Clone, PartialEq)]
pub struct Look {
    /// What the user has set.
    pub settings: Settings,
    /// The theme that is named there, or the first one where there is none of that name.
    pub theme: Theme,
    /// What it speaks.
    pub language: Language,
    /// Every two of its colours of which the one is too little told from the other.
    pub low: Vec<Contrast>,
    /// What is wrong with the files, for the user to read.
    pub wrong: Vec<String>,
    /// The file into which the theme has been written last, if it is still the same one.
    pub written: Option<String>,
    /// The name and the title of every theme that there is, the user's own behind the others.
    pub themes: Vec<(String, String)>,
    /// Where the user's files lie, if anywhere.
    pub folder: Option<PathBuf>,
}

impl Default for Look {
    fn default() -> Self {
        Store::default().look(Settings::default(), Vec::new(), Desktop::default())
    }
}

impl Store {
    /// The user's own: where the environment says so, or in the maker's folder where the system has such files.
    #[must_use]
    pub fn of_the_user() -> Self {
        let of = |name: &str| std::env::var_os(name);
        Self(match of(FOLDER) {
            Some(own) => Some(PathBuf::from(own)).filter(|own| own.is_absolute()),
            None => system::folder(of).map(|folder| folder.join("yumakakei").join("Keptone")),
        })
    }

    /// One in a folder, which is made once there is something to keep in it.
    #[must_use]
    pub const fn new(folder: PathBuf) -> Self {
        Self(Some(folder))
    }

    /// The folder.
    #[must_use]
    pub fn folder(&self) -> Option<&Path> {
        self.0.as_deref()
    }

    /// What the settings' file has now, and what is wrong with it; none where there is no folder that might have one.
    #[must_use]
    pub fn settings(&self) -> Option<(Settings, Vec<String>)> {
        let path = self.folder()?.join(SETTINGS);
        let said = |wrong: &dyn ToString| format!("{SETTINGS}: {}", wrong.to_string());
        Some(match fs::read(path).map(|file| Settings::read(&file)) {
            Ok(Ok((settings, wrong))) => (settings, wrong.iter().map(|wrong| said(wrong)).collect()),
            Ok(Err(wrong)) => (Settings::default(), vec![said(&wrong)]),
            Err(error) if error.kind() == io::ErrorKind::NotFound => (Settings::default(), Vec::new()),
            Err(error) => (Settings::default(), vec![said(&error)]),
        })
    }

    /// Keeps what has been changed of the settings. A file that is none goes by another name first, so that whoever has
    /// written it finds it.
    ///
    /// # Errors
    ///
    /// Where the system does not let it.
    pub fn keep(&self, settings: &Settings, before: &Settings) -> io::Result<()> {
        let Some(folder) = self.folder() else { return Ok(()) };
        fs::create_dir_all(folder)?;
        let path = folder.join(SETTINGS);
        // Where the file lies elsewhere and this is a link to it, it stays there.
        let path = fs::canonicalize(&path).unwrap_or(path);
        let file = match fs::read(&path) {
            Err(error) if error.kind() != io::ErrorKind::NotFound => return Err(error),
            file => file.ok(),
        };
        let own = match file.as_deref().map(Whole::read) {
            Some(Ok(whole)) => settings.put_into(whole.members(), before),
            other => {
                if other.is_some() {
                    fs::rename(&path, folder.join(BROKEN))?;
                }
                settings.put_into(core::iter::empty(), before)
            }
        };
        write(&path, json::write(&Value::Object(own)).as_bytes())
    }

    /// Writes a theme into a file of the user's own, by a name that none there has, so that the user has one to change; and
    /// gives the file's name. Its other variant is the other one's of that name, as long as there is none yet.
    ///
    /// # Errors
    ///
    /// Where there is no folder, or where the system does not let it.
    pub fn export(&self, theme: &Theme) -> io::Result<String> {
        let folder = self.folder().ok_or(io::ErrorKind::NotFound)?.join(THEMES);
        fs::create_dir_all(&folder)?;
        // Of one that has such a name already the next one.
        let counted = |text: &str, before: char| -> String {
            let last = text.rsplit_once(before).filter(|(_, last)| last.parse::<u64>().is_ok());
            last.map_or(text, |(first, _)| first).to_owned()
        };
        let name = counted(theme.name.strip_prefix("my-").unwrap_or(&theme.name), '-');
        let title = counted(theme.title.strip_prefix("My ").unwrap_or(&theme.title), ' ');
        let is_one = |sign: char| sign.is_alphanumeric() || sign == '-' || sign == '_';
        let mut number = 1u64;
        loop {
            let (mut own, is_first) = (theme.clone(), number == 1);
            own.name = if is_first {
                format!("my-{name}")
            } else {
                format!("my-{name}-{number}")
            };
            own.title = if is_first {
                format!("My {title}")
            } else {
                format!("My {title} {number}")
            };
            // Whatever a system has no file's name for.
            let stem = own.name.replace(|sign| !is_one(sign), "_");
            let file = format!("{stem}-{}.{THEME}", own.variant.name());
            let path = folder.join(&file);
            match OpenOptions::new().write(true).create_new(true).open(&path) {
                Err(error) if error.kind() == io::ErrorKind::AlreadyExists => number += 1,
                Err(error) => return Err(error),
                Ok(mut new) => {
                    let done = new.write_all(own.write().as_bytes()).and_then(|()| new.sync_all());
                    if done.is_err() {
                        // What there is of it is none.
                        let _ = fs::remove_file(&path);
                    }
                    return done.map(|()| file);
                }
            }
        }
    }

    /// The themes of the user's own, each with its file's name: what it says, or what is wrong with it.
    #[must_use]
    pub fn themes(&self) -> Vec<(String, Result<Theme, Error>)> {
        let entries = self.folder().and_then(|folder| fs::read_dir(folder.join(THEMES)).ok());
        let mut paths: Vec<PathBuf> = entries
            .into_iter()
            .flatten()
            .filter_map(|entry| Some(entry.ok()?.path()))
            .filter(|path| path.extension().is_some_and(|extension| extension == THEME))
            .collect();
        paths.sort();
        let read = |path: PathBuf| {
            let [name, stem] = [path.file_name()?, path.file_stem()?].map(|name| name.to_string_lossy().into_owned());
            let theme = Theme::read(&fs::read(path).ok()?, &stem);
            Some((name, theme.map(|(theme, _)| theme)))
        };
        paths.into_iter().filter_map(read).collect()
    }

    /// What settings come to, of whose file something is wrong already, on a desktop. A theme of the user's own goes before a
    /// built-in one of its name, and one that comes in one variant alone is that whichever is asked for. Everything is dark
    /// where that is the desktop's word and it says nothing.
    #[must_use]
    pub fn look(&self, settings: Settings, mut wrong: Vec<String>, desktop: Desktop) -> Look {
        let variant = settings.variant.or(desktop.variant).unwrap_or_default();
        let built_in = Theme::names().filter_map(|name| Theme::built_in(name, variant));
        let mut themes: Vec<(String, String)> = built_in.map(|theme| (theme.name, theme.title)).collect();
        let mut own = Vec::new();
        for (file, theme) in self.themes() {
            match theme {
                Ok(theme) => {
                    match themes.iter_mut().find(|(name, _)| *name == theme.name) {
                        Some((_, title)) => title.clone_from(&theme.title),
                        None => themes.push((theme.name.clone(), theme.title.clone())),
                    }
                    if theme.name == settings.theme {
                        own.push(theme);
                    }
                }
                Err(error) => wrong.push(format!("{file}: {error}")),
            }
        }
        let place = own.iter().position(|theme| theme.variant == variant);
        let own = place
            .or_else(|| (!own.is_empty()).then_some(0))
            .map(|place| own.swap_remove(place));
        let theme = own.or_else(|| Theme::built_in(&settings.theme, variant));
        let theme = theme.unwrap_or_else(|| {
            wrong.push(format!("there is no theme of the name `{}`", settings.theme));
            Theme::built_in(&Settings::default().theme, variant).unwrap_or_else(Theme::membrane)
        });
        Look {
            language: settings.language.unwrap_or(desktop.language),
            low: contrasts(&theme).into_iter().filter(Contrast::is_low).collect(),
            settings,
            theme,
            wrong,
            written: None,
            themes,
            folder: self.0.clone(),
        }
    }
}

/// Writes a file whole, or leaves the one that there is.
fn write(path: &Path, bytes: &[u8]) -> io::Result<()> {
    let beside = path.with_extension(format!("{}.new", std::process::id()));
    let written = File::create(&beside).and_then(|mut file| {
        file.write_all(bytes)?;
        file.sync_all()
    });
    let done = written.and_then(|()| fs::rename(&beside, path));
    if done.is_err() {
        // What there is of it is of no use.
        let _ = fs::remove_file(&beside);
    }
    done
}

#[cfg(test)]
mod tests {
    use super::write;
    use std::fs;

    #[test]
    fn what_takes_no_place_is_not_left_beside_it() {
        let folder = std::env::temp_dir().join(format!("keptone-write-{}", std::process::id()));
        // Where the file would be there is a folder with something in it.
        let path = folder.join("settings.json");
        fs::create_dir_all(path.join("own")).unwrap();
        let written = write(&path, b"{}");
        let left = fs::read_dir(&folder).unwrap().count();
        fs::remove_dir_all(&folder).unwrap();
        assert!(written.is_err());
        assert_eq!(left, 1);
    }
}
