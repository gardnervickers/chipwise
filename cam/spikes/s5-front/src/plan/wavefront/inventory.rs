//! Optional counts of front and recovery decisions made while planning one section.

use std::{cell::RefCell, collections::BTreeMap};

thread_local! {
    static COUNTS: RefCell<Option<BTreeMap<&'static str, usize>>> = const { RefCell::new(None) };
}

pub(super) fn section<T>(level: usize, plan: impl FnOnce() -> T) -> T {
    if crate::spike_flag("S5_FRONT_INVENTORY").is_none() {
        return plan();
    }
    COUNTS.with_borrow_mut(|counts| *counts = Some(BTreeMap::new()));
    let result = plan();
    COUNTS.with_borrow_mut(|counts| {
        if let Some(counts) = counts.take() {
            let values = counts
                .iter()
                .map(|(site, count)| format!(" {site}={count}"))
                .collect::<String>();
            eprintln!("s5 front inventory L{level}{values}");
        }
    });
    result
}

pub(super) fn mark(site: &'static str) {
    COUNTS.with_borrow_mut(|counts| {
        if let Some(counts) = counts {
            *counts.entry(site).or_default() += 1;
        }
    });
}
