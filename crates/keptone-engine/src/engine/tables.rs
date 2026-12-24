// SPDX-FileCopyrightText: 2026 Yuma Kakei <yumasansansan@gmail.com>
// SPDX-License-Identifier: AGPL-3.0-or-later
//
// This file is part of Keptone. The SPDX lines name its copyright holder and its
// license, in the machine-readable form of the REUSE specification: the GNU
// Affero General Public License, version 3 or any later version
// (LICENSES/AGPL-3.0-or-later.txt).

//! The tables of the Kapteyn coefficients that the engines of a process share (MATH §9.5,
//! DESIGN §5): each follows from two settings alone, and takes most of the time in which an
//! engine is prepared.

use std::sync::{Arc, Mutex, MutexGuard, PoisonError, Weak};

use keptone_math::kapteyn::Table;

/// The bits of the two numbers from which a table follows, βₘₐₓ and ε.
type Key = [u64; 2];

/// The tables that an engine has, by what each follows from.
static TABLES: Mutex<Vec<(Key, Weak<Table>)>> = Mutex::new(Vec::new());

/// Those tables, whatever a panic, as a test's, left of them.
fn tables() -> MutexGuard<'static, Vec<(Key, Weak<Table>)>> {
    TABLES.lock().unwrap_or_else(PoisonError::into_inner)
}

/// The table of a key among some, where an engine still has it.
fn held(tables: &[(Key, Weak<Table>)], key: Key) -> Option<Arc<Table>> {
    tables.iter().find(|(of, _)| *of == key)?.1.upgrade()
}

/// The table for β up to βₘₐₓ and ε ([`Table::new`]): the one that another engine of the process
/// has, or a new one, for which no other engine waits; none where it cannot be made.
pub(super) fn shared(beta_max: f64, epsilon: f64) -> Option<Arc<Table>> {
    let key = [beta_max, epsilon].map(f64::to_bits);
    if let Some(table) = held(&tables(), key) {
        return Some(table);
    }
    let made = Arc::new(Table::new(beta_max, epsilon)?);
    let mut tables = tables();
    // Another thread may have made it meanwhile, and those that no engine has go.
    tables.retain(|(_, table)| table.strong_count() > 0);
    if let Some(table) = held(&tables, key) {
        return Some(table);
    }
    tables.push((key, Arc::downgrade(&made)));
    Some(made)
}

#[cfg(test)]
mod tests {
    use std::sync::{Arc, Weak};

    use super::shared;

    #[test]
    fn a_table_lasts_as_long_as_someone_has_it() {
        // Settings that no other test asks for.
        let of = |epsilon| shared(0.123, epsilon).expect("a table");
        let (one, other) = (of(1e-3), of(1e-3));
        assert!(Arc::ptr_eq(&one, &other));
        // Another threshold has another, and so has another reach.
        assert!(!Arc::ptr_eq(&one, &of(2e-3)));
        let wider = shared(0.234, 1e-3).expect("a table");
        assert_eq!(wider.beta_max().to_bits(), 0.234_f64.to_bits());
        let left: Weak<_> = Arc::downgrade(&one);
        drop(one);
        assert!(left.upgrade().is_some());
        drop(other);
        assert!(left.upgrade().is_none(), "the tables that are shared keep none");
        assert_eq!(of(1e-3).beta_max().to_bits(), 0.123_f64.to_bits());
        assert!(shared(1.0, 1e-3).is_none());
    }
}
