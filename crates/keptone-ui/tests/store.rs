// SPDX-FileCopyrightText: 2026-2027 Yuma Kakei <yumasansansan@gmail.com>
// SPDX-License-Identifier: AGPL-3.0-or-later
//
// This file is part of Keptone. The SPDX lines name its copyright holder and its
// license, in the machine-readable form of the REUSE specification: the GNU
// Affero General Public License, version 3 or any later version
// (LICENSES/AGPL-3.0-or-later.txt).
//! The files that a user has for every editor (docs/DESIGN.md §7.6), in folders of the tests' own: the settings, how they are
//! kept, and themes.

use keptone_ui::settings::Settings;
use keptone_ui::store::{Desktop, Look, Store};
use keptone_ui::theme::{Theme, Variant};
use keptone_ui::words::Language;
use std::ffi::OsString;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU32, Ordering};

#[path = "../src/store/macos.rs"]
mod macos;
#[cfg(unix)]
#[path = "store/unix.rs"]
mod unix;
#[path = "../src/store/windows.rs"]
mod windows;
#[path = "../src/store/xdg.rs"]
mod xdg;

/// A folder that goes with its test, in which nothing is yet, not even itself.
struct Folder(PathBuf);

impl Folder {
    fn new() -> Self {
        static COUNT: AtomicU32 = AtomicU32::new(0);
        let number = COUNT.fetch_add(1, Ordering::Relaxed);
        Self(std::env::temp_dir().join(format!("keptone-store-{}-{number}", std::process::id())))
    }

    fn store(&self) -> Store {
        Store::new(self.0.clone())
    }

    fn write(&self, name: &str, text: &str) {
        let path = self.0.join(name);
        std::fs::create_dir_all(path.parent().unwrap()).unwrap();
        std::fs::write(path, text).unwrap();
    }

    fn read(&self, name: &str) -> String {
        std::fs::read_to_string(self.0.join(name)).unwrap()
    }

    /// The names of what is in it.
    fn names(&self) -> Vec<String> {
        let entries = std::fs::read_dir(&self.0).unwrap();
        let mut names: Vec<String> = entries
            .map(|entry| entry.unwrap().file_name().into_string().unwrap())
            .collect();
        names.sort();
        names
    }
}

impl Drop for Folder {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

fn light(settings: &Settings) -> Settings {
    Settings {
        variant: Some(Variant::Light),
        ..settings.clone()
    }
}

#[test]
fn settings_are_kept_and_found_again() {
    let (folder, default) = (Folder::new(), Settings::default());
    let store = folder.store();
    // Until there is something to keep there is nothing.
    assert_eq!(store.settings(), Some((default.clone(), Vec::new())));
    assert!(!folder.0.exists());
    store.keep(&light(&default), &default).unwrap();
    assert_eq!(folder.read("settings.json"), "{\n  \"ui.variant\": \"light\"\n}\n");
    assert_eq!(folder.store().settings(), Some((light(&default), Vec::new())));
    // What another program has changed meanwhile stays.
    let mut others = light(&default);
    others.theme = "city-night".to_owned();
    folder.store().keep(&others, &light(&default)).unwrap();
    store.keep(&default, &light(&default)).unwrap();
    assert_eq!(folder.read("settings.json"), "{\n  \"ui.theme\": \"city-night\"\n}\n");
    // And nothing else is left beside it.
    assert_eq!(folder.names(), ["settings.json"]);
}

#[test]
fn a_file_that_is_none_goes_by_another_name_once_something_is_changed() {
    let (folder, default) = (Folder::new(), Settings::default());
    let store = folder.store();
    folder.write("settings.json", "{\n  \"ui.theme\": \"city-night\",\n}");
    let (settings, wrong) = store.settings().unwrap();
    assert_eq!(settings, default);
    assert_eq!(wrong.len(), 1);
    assert!(
        wrong[0].starts_with("settings.json: ") && wrong[0].ends_with("at line 3, column 1"),
        "{wrong:?}"
    );
    assert_eq!(folder.names(), ["settings.json"]);
    store.keep(&light(&default), &default).unwrap();
    assert_eq!(folder.names(), ["settings.broken.json", "settings.json"]);
    assert_eq!(
        folder.read("settings.broken.json"),
        "{\n  \"ui.theme\": \"city-night\",\n}"
    );
    assert_eq!(store.settings(), Some((light(&default), Vec::new())));
    // One with a wrong value is a file all the same, which keeps it.
    folder.write("settings.json", "{\"ui.theme\": 7, \"ui.variant\": \"light\"}");
    assert_eq!(
        store.settings(),
        Some((
            light(&default),
            vec!["settings.json: /ui.theme: not a text, at line 1, column 2".to_owned()]
        ))
    );
    store.keep(&default, &light(&default)).unwrap();
    assert_eq!(folder.read("settings.json"), "{\n  \"ui.theme\": 7\n}\n");
}

#[test]
fn what_cannot_be_kept_is_said_and_leaves_what_there_is() {
    let (folder, default) = (Folder::new(), Settings::default());
    // Where the folder would be there is a file.
    folder.write("place", "something");
    let store = Store::new(folder.0.join("place"));
    assert!(store.keep(&light(&default), &default).is_err());
    assert_eq!(folder.read("place"), "something");
    let (settings, _) = store.settings().unwrap();
    assert_eq!(settings, default);
    // Where the file would be there is a folder.
    folder.write("own/settings.json/other", "something");
    let store = Store::new(folder.0.join("own"));
    let (settings, wrong) = store.settings().unwrap();
    assert_eq!((settings, wrong.len()), (default.clone(), 1));
    assert!(store.keep(&light(&default), &default).is_err());
    assert_eq!(folder.read("own/settings.json/other"), "something");
    // And one without a folder has nothing, and keeps nothing.
    let nowhere = Store::default();
    assert_eq!((nowhere.settings(), nowhere.folder()), (None, None));
    nowhere.keep(&light(&default), &default).unwrap();
    assert_eq!(nowhere.look(default, Vec::new(), Desktop::default()), Look::default());
}

#[test]
fn an_editor_speaks_what_the_user_has_set_or_what_the_system_speaks() {
    let store = Store::default();
    for language in Language::ALL {
        for own in [None, Some(Language::English), Some(Language::Japanese)] {
            let settings = Settings {
                language: own,
                ..Settings::default()
            };
            let desktop = Desktop {
                language,
                ..Desktop::default()
            };
            assert_eq!(
                store.look(settings, Vec::new(), desktop).language,
                own.unwrap_or(language)
            );
        }
    }
}

#[test]
fn everything_is_as_dark_as_the_user_has_set_or_as_the_desktop_says() {
    let both = [Some(Variant::Dark), Some(Variant::Light)];
    for said in [None].into_iter().chain(both) {
        for own in [None].into_iter().chain(both) {
            let settings = Settings {
                variant: own,
                ..Settings::default()
            };
            let desktop = Desktop {
                variant: said,
                ..Desktop::default()
            };
            let look = Store::default().look(settings, Vec::new(), desktop);
            assert_eq!(
                look.theme.variant,
                own.or(said).unwrap_or(Variant::Dark),
                "{own:?}, {said:?}"
            );
        }
    }
}

#[test]
fn a_theme_is_the_user_s_own_or_a_built_in_one() {
    let folder = Folder::new();
    let store = folder.store();
    let look = |theme: &str, variant: Variant| {
        let settings = Settings {
            theme: theme.to_owned(),
            variant: Some(variant),
            ..Settings::default()
        };
        let look = store.look(settings.clone(), vec!["before".to_owned()], Desktop::default());
        assert_eq!(look.settings, settings);
        assert_eq!(look.wrong[0], "before");
        (look.theme, look.wrong[1..].to_vec())
    };
    let built_in = |name: &str, variant: Variant| Theme::built_in(name, variant).unwrap();
    for variant in [Variant::Dark, Variant::Light] {
        assert_eq!(
            look("city-night", variant),
            (built_in("city-night", variant), Vec::new())
        );
        // One that there is not is the first one, in that variant.
        let missing = vec!["there is no theme of the name `paper`".to_owned()];
        assert_eq!(look("paper", variant), (built_in("membrane", variant), missing));
    }
    let paper = |variant: &str, accent: &str| {
        format!(
            "{{\"base\": \"membrane\", \"name\": \"paper\", \"variant\": \"{variant}\", \"colors\": {{\"accent\": \"{accent}\"}}}}"
        )
    };
    folder.write("themes/b.keptone-theme", &paper("dark", "#111111"));
    let (dark, wrong) = look("paper", Variant::Dark);
    assert_eq!(
        (dark.name.as_str(), dark.accent.srgb(), wrong.len()),
        ("paper", [0x11, 0x11, 0x11, 255], 0)
    );
    // It is that as well where the other variant is asked for, until there is one.
    assert_eq!(look("paper", Variant::Light), (dark.clone(), Vec::new()));
    folder.write("themes/a.keptone-theme", &paper("light", "#222222"));
    assert_eq!(look("paper", Variant::Light).0.accent.srgb(), [0x22, 0x22, 0x22, 255]);
    assert_eq!(look("paper", Variant::Dark).0, dark);
    // By the desktop's word as by the user's.
    for (variant, accent) in [(Variant::Light, 0x22), (Variant::Dark, 0x11)] {
        let settings = Settings {
            theme: "paper".to_owned(),
            variant: None,
            ..Settings::default()
        };
        let desktop = Desktop {
            variant: Some(variant),
            ..Desktop::default()
        };
        let own = store.look(settings, Vec::new(), desktop).theme;
        assert_eq!((own.variant, own.accent.srgb()[0]), (variant, accent));
    }
    // One of a built-in one's name takes that one's place, and one without a name has its file's.
    folder.write("themes/city-night.keptone-theme", "{\"base\": \"membrane\"}");
    assert_eq!(
        look("city-night", Variant::Dark).0.accent,
        built_in("membrane", Variant::Dark).accent
    );
    // Others are told of, and whatever is no theme's file is passed over.
    folder.write("themes/c.keptone-theme", "{\"base\": \"mine\"}");
    folder.write("themes/notes.txt", "{");
    let wrong = vec!["c.keptone-theme: /base: not the name of a built-in theme, at line 1, column 2".to_owned()];
    assert_eq!(look("paper", Variant::Dark), (dark, wrong));
    let names: Vec<(String, bool)> = store
        .themes()
        .into_iter()
        .map(|(name, theme)| (name, theme.is_ok()))
        .collect();
    let names: Vec<(&str, bool)> = names.iter().map(|(name, is_one)| (name.as_str(), *is_one)).collect();
    let expected = [
        ("a.keptone-theme", true),
        ("b.keptone-theme", true),
        ("c.keptone-theme", false),
        ("city-night.keptone-theme", true),
    ];
    assert_eq!(names, expected);
}

#[test]
fn a_theme_is_written_into_a_file_of_its_own() {
    let folder = Folder::new();
    let store = folder.store();
    let built_in = |name: &str, variant: Variant| Theme::built_in(name, variant).unwrap();
    let (dark, light) = (
        built_in("city-night", Variant::Dark),
        built_in("city-night", Variant::Light),
    );
    let read = |file: &str| {
        let text = folder.read(&format!("themes/{file}"));
        Theme::read(text.as_bytes(), "").unwrap().0
    };
    let called = |theme: &Theme, name: &str, title: &str| {
        let mut own = theme.clone();
        (own.name, own.title) = (name.to_owned(), title.to_owned());
        own
    };
    // Its other variant has the same name, and whatever is there already stays as it is.
    for (theme, file, name, title) in [
        (&dark, "my-city-night-dark", "my-city-night", "My City Night"),
        (&light, "my-city-night-light", "my-city-night", "My City Night"),
        (&light, "my-city-night-2-light", "my-city-night-2", "My City Night 2"),
        (&dark, "my-city-night-2-dark", "my-city-night-2", "My City Night 2"),
        (&dark, "my-city-night-3-dark", "my-city-night-3", "My City Night 3"),
    ] {
        let file = format!("{file}.keptone-theme");
        assert_eq!(store.export(theme).unwrap(), file);
        assert_eq!(read(&file), called(theme, name, title));
    }
    // Of one of these there is the next one, and it is one that the user may choose.
    let second = read("my-city-night-2-dark.keptone-theme");
    assert_eq!(store.export(&second).unwrap(), "my-city-night-4-dark.keptone-theme");
    let settings = Settings {
        theme: "my-city-night-4".to_owned(),
        ..Settings::default()
    };
    let look = store.look(settings, Vec::new(), Desktop::default());
    assert_eq!(look.theme, called(&dark, "my-city-night-4", "My City Night 4"));
    assert_eq!((look.wrong.len(), look.themes.len()), (0, Theme::names().count() + 4));
    // What no file can be called is something else there, and the same in it.
    let odd = called(&dark, "../a b: \u{97f3}\u{8272}?", "A 1");
    let file = store.export(&odd).unwrap();
    assert_eq!(file, "my-___a_b__\u{97f3}\u{8272}_-dark.keptone-theme");
    assert_eq!(read(&file), called(&dark, "my-../a b: \u{97f3}\u{8272}?", "My A"));
    // Without a folder, or where that is none, there is nothing.
    assert!(Store::default().export(&dark).is_err());
    let other = Folder::new();
    other.write("themes", "a file");
    assert!(other.store().export(&dark).is_err());
    assert_eq!(other.names(), ["themes"]);
}

#[test]
fn what_is_too_little_told_apart_is_said_of_a_theme() {
    let folder = Folder::new();
    let look = |theme: &str| {
        let settings = Settings {
            theme: theme.to_owned(),
            ..Settings::default()
        };
        folder.store().look(settings, Vec::new(), Desktop::default())
    };
    for name in Theme::names() {
        assert_eq!(look(name).low, []);
    }
    // One grey lies upon its own shade everywhere.
    folder.write(
        "themes/grey.keptone-theme",
        "{\"base\": \"membrane\", \"colors\": {\"text\": \"#1F1A15\"}}",
    );
    let low = look("grey").low;
    assert_eq!(low.len(), 7);
    assert!(low.iter().all(|own| own.is_low() && own.names[0] == "text"));
}

#[test]
fn every_theme_that_there_is_has_its_name_and_title() {
    let folder = Folder::new();
    let look = || folder.store().look(Settings::default(), Vec::new(), Desktop::default());
    let built_in = |name: &str| {
        let theme = Theme::built_in(name, Variant::Dark).unwrap();
        (theme.name, theme.title)
    };
    let mut every: Vec<(String, String)> = Theme::names().map(built_in).collect();
    assert_eq!((look().themes, look().folder), (every.clone(), Some(folder.0.clone())));
    assert_eq!(
        Store::default()
            .look(Settings::default(), Vec::new(), Desktop::default())
            .folder,
        None
    );
    // The user's own lie behind those, one for both of its variants, and one that takes the place of another has its own title.
    let of = |name: &str, variant: &str, title: &str| {
        format!("{{\"base\": \"membrane\", \"name\": \"{name}\", \"variant\": \"{variant}\", \"title\": \"{title}\"}}")
    };
    folder.write("themes/a.keptone-theme", &of("paper", "dark", "Paper"));
    folder.write("themes/b.keptone-theme", &of("paper", "light", "Paper"));
    folder.write("themes/c.keptone-theme", &of("membrane", "dark", "Mine"));
    folder.write("themes/d.keptone-theme", "{");
    every.push(("paper".to_owned(), "Paper".to_owned()));
    let place = every.iter().position(|(name, _)| name == "membrane").unwrap();
    every[place].1 = "Mine".to_owned();
    assert_eq!(look().themes, every);
}

/// What an environment of these has by a name.
fn by<'a>(every: &'a [(&'a str, &'a str)]) -> impl Fn(&str) -> Option<OsString> + 'a {
    |name| {
        every
            .iter()
            .find(|(own, _)| *own == name)
            .map(|(_, value)| OsString::from(value))
    }
}

#[test]
fn each_system_has_a_folder_for_a_user_s_files() {
    // A path that is one for the system on which the test runs.
    let root = std::env::temp_dir();
    let home = root.to_str().unwrap();
    let elsewhere = root.join("elsewhere");
    let elsewhere = elsewhere.to_str().unwrap();
    assert_eq!(
        windows::folder(by(&[("APPDATA", home), ("HOME", elsewhere)])),
        Some(root.clone())
    );
    assert_eq!(windows::folder(by(&[("HOME", home)])), None);
    let library = Path::new(home).join("Library").join("Application Support");
    assert_eq!(macos::folder(by(&[("HOME", home)])), Some(library));
    let config = Path::new(home).join(".config");
    assert_eq!(xdg::folder(by(&[("HOME", home)])), Some(config.clone()));
    let both = [("HOME", home), ("XDG_CONFIG_HOME", elsewhere)];
    assert_eq!(xdg::folder(by(&both)), Some(PathBuf::from(elsewhere)));
    // One that begins nowhere is none.
    assert_eq!(
        xdg::folder(by(&[("HOME", home), ("XDG_CONFIG_HOME", "own")])),
        Some(config)
    );
    for folder in [
        windows::folder(by(&[("APPDATA", "own")])),
        macos::folder(by(&[("HOME", "own")])),
        xdg::folder(by(&[])),
    ] {
        assert_eq!(folder, None);
    }
    // The tests have none, by the variable that names one (.cargo/config.toml), and never a user's.
    assert_eq!(std::env::var_os("KEPTONE_FOLDER"), Some("none".into()));
    assert_eq!(Store::of_the_user(), Store::default());
}
