//! Who is running from which of Lucerna's Java runtimes, inside this process.
//!
//! A runtime folder may be replaced only while nothing runs from it: a JVM
//! opens files of its home long after it started. A game, an own server or an
//! installer tool holds a [`JreLease`] for as long as its process may live;
//! [`swap_if_idle`] runs a replacement only when there is none, under the same
//! lock a lease is taken with, so none can begin halfway.
//!
//! This sees leases of this launcher process only. A game that outlived an
//! earlier launcher is `platform::runtime_in_use`'s job.

use std::collections::HashMap;
use std::sync::{Arc, Mutex, MutexGuard, OnceLock};

/// Live leases per component. Held across a swap (two renames and the removal of
/// the previous build), never across a download or an `await`.
fn leases() -> MutexGuard<'static, HashMap<String, usize>> {
    static LEASES: OnceLock<Mutex<HashMap<String, usize>>> = OnceLock::new();
    LEASES
        .get_or_init(Default::default)
        .lock()
        // A count is whole after every statement, so a panic elsewhere while
        // the lock was held left nothing half-written.
        .unwrap_or_else(|p| p.into_inner())
}

/// A process is running, or about to run, from this component's folder.
#[derive(Debug)]
#[must_use = "the runtime may be replaced as soon as the lease is dropped"]
pub struct JreLease {
    component: String,
}

impl Drop for JreLease {
    fn drop(&mut self) {
        let mut map = leases();
        if let Some(n) = map.get_mut(&self.component) {
            *n -= 1;
            if *n == 0 {
                map.remove(&self.component);
            }
        }
    }
}

/// Keep `component`'s folder in place until the lease is dropped. Waits for a
/// swap that is under way.
pub fn lease(component: &str) -> JreLease {
    *leases().entry(component.to_string()).or_default() += 1;
    JreLease {
        component: component.to_string(),
    }
}

/// Whether anything holds a lease on `component` now. For the early answer
/// before a download; only [`swap_if_idle`] is safe to act on.
pub fn is_leased(component: &str) -> bool {
    leases().contains_key(component)
}

/// Run `swap` unless `component` is leased; `None` when it is.
pub fn swap_if_idle<T>(component: &str, swap: impl FnOnce() -> T) -> Option<T> {
    let map = leases();
    if map.contains_key(component) {
        return None;
    }
    let done = swap();
    drop(map);
    Some(done)
}

/// One update of a component at a time: a second caller waits here, then finds
/// the runtime the first one installed.
pub fn update_lock(component: &str) -> Arc<tokio::sync::Mutex<()>> {
    static LOCKS: OnceLock<Mutex<HashMap<String, Arc<tokio::sync::Mutex<()>>>>> = OnceLock::new();
    LOCKS
        .get_or_init(Default::default)
        .lock()
        .unwrap_or_else(|p| p.into_inner())
        .entry(component.to_string())
        .or_default()
        .clone()
}

#[cfg(test)]
mod tests {
    use super::*;

    // Each test uses its own component name: the table is process-wide.

    #[test]
    fn a_lease_holds_off_a_swap_until_the_last_one_is_dropped() {
        let c = "slots-test-held";
        let first = lease(c);
        let second = lease(c);
        assert_eq!(swap_if_idle(c, || "swapped"), None);
        drop(first);
        assert!(is_leased(c));
        assert_eq!(swap_if_idle(c, || "swapped"), None);
        drop(second);
        assert!(!is_leased(c));
        assert_eq!(swap_if_idle(c, || "swapped"), Some("swapped"));
    }

    #[test]
    fn a_lease_on_another_component_does_not_hold_off_this_one() {
        let _other = lease("slots-test-other");
        assert_eq!(swap_if_idle("slots-test-this", || 1), Some(1));
    }

    #[test]
    fn a_lease_taken_during_a_swap_waits_for_it() {
        let c = "slots-test-race";
        let (entered_tx, entered_rx) = std::sync::mpsc::channel();
        let swapping = std::thread::spawn(move || {
            swap_if_idle(c, || {
                entered_tx.send(()).unwrap();
                std::thread::sleep(std::time::Duration::from_millis(80));
                std::time::Instant::now()
            })
            .unwrap()
        });
        entered_rx.recv().unwrap();
        let _l = lease(c);
        let leased_at = std::time::Instant::now();
        assert!(leased_at >= swapping.join().unwrap());
    }
}
