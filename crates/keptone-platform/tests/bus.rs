// SPDX-FileCopyrightText: 2027 Yuma Kakei <yumasansansan@gmail.com>
// SPDX-License-Identifier: AGPL-3.0-or-later
//
// This file is part of Keptone. The SPDX lines name its copyright holder and its
// license, in the machine-readable form of the REUSE specification: the GNU
// Affero General Public License, version 3 or any later version
// (LICENSES/AGPL-3.0-or-later.txt).

//! Whether everything is to be dark, as the desktop says over the session's bus (docs/DESIGN.md §8.6): on a bus of the
//! tests' own.
#![cfg(target_os = "linux")]

#[allow(dead_code, reason = "each test takes a part of it")]
mod session;

use keptone_platform::{Shade, wait};
use session::{Has, Session};
use std::time::{Duration, Instant};

/// Waits until the desktop has said that.
fn wait_for(shade: &mut Shade, is_dark: Option<bool>) {
    let begin = Instant::now();
    while shade.is_dark() != is_dark {
        assert!(begin.elapsed() < Duration::from_secs(5));
        // It is woken as there is something to hear.
        wait(&mut [], None, Some(shade), Some(begin + Duration::from_secs(5)));
    }
}

#[test]
fn the_desktop_says_it_at_once_and_as_it_changes() {
    for has in [Has::Both, Has::Older] {
        for (own, is_dark) in [(0, None), (1, Some(true)), (2, Some(false))] {
            let session = Session::new(has, own);
            // Of the places at which it may be, the first at which there is one.
            let mut shade = Shade::on(&format!("unix:path=/nowhere/at all;{}", session.address));
            // It has waited for that.
            assert_eq!(shade.is_dark(), is_dark, "{has:?}");
            for (own, is_dark) in [(2, Some(false)), (1, Some(true)), (0, None), (1, Some(true))] {
                session.change(own);
                wait_for(&mut shade, is_dark);
            }
        }
    }
}

#[test]
fn nobody_waits_long_for_a_desktop_that_says_nothing() {
    for (has, longest) in [(Has::None, 90), (Has::NoWay, 90), (Has::Silence, 1_000)] {
        let session = Session::new(has, 1);
        let begin = Instant::now();
        let mut shade = Shade::on(&session.address);
        assert_eq!(shade.is_dark(), None, "{has:?}");
        assert!(
            begin.elapsed() < Duration::from_millis(longest),
            "{has:?}: {:?}",
            begin.elapsed()
        );
    }
}

#[test]
fn what_it_has_said_holds_once_it_has_gone_or_says_nothing_of_use() {
    let own = Session::new(Has::Both, 2);
    let [mut one, mut other] = [Shade::on(&own.address), Shade::default()];
    drop(own);
    // There is nothing to be waited for any more, once that has been heard of.
    let begin = Instant::now();
    while begin.elapsed() < Duration::from_millis(30) {
        assert_eq!((one.is_dark(), other.is_dark()), (Some(false), None));
        wait(&mut [], None, Some(&one), Some(begin + Duration::from_millis(30)));
    }
    let own = Session::new(Has::Both, 1);
    let mut shade = Shade::on(&own.address);
    own.babble();
    own.change(2);
    let begin = Instant::now();
    let mut waits = 0;
    while begin.elapsed() < Duration::from_millis(60) {
        assert_eq!(shade.is_dark(), Some(true));
        wait(&mut [], None, Some(&shade), Some(begin + Duration::from_millis(60)));
        waits += 1;
    }
    assert!(waits < 10, "{waits}");
}
