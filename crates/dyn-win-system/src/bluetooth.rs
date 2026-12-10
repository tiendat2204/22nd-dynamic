//! Bluetooth audio connect / disconnect, derived from endpoint topology changes.

use dyn_core::BluetoothEvent;
use std::collections::BTreeSet;

/// Compares two snapshots of the *connected* Bluetooth audio device names and returns the
/// events to emit: disconnects first, then connects (so the last thing shown is a connect when
/// one headset replaces another).
pub(crate) fn diff_connections(
    prev: &BTreeSet<String>,
    cur: &BTreeSet<String>,
) -> Vec<BluetoothEvent> {
    let gone = prev.difference(cur).map(|n| BluetoothEvent {
        name: n.clone(),
        connected: false,
        battery: None,
        announce: true,
    });
    let new = cur.difference(prev).map(|n| BluetoothEvent {
        name: n.clone(),
        connected: true,
        battery: None,
        announce: true,
    });
    gone.chain(new).collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn set(names: &[&str]) -> BTreeSet<String> {
        names.iter().map(|s| s.to_string()).collect()
    }

    fn ev(name: &str, connected: bool) -> BluetoothEvent {
        BluetoothEvent { name: name.into(), connected, battery: None, announce: true }
    }

    #[test]
    fn no_change_no_events() {
        assert!(diff_connections(&set(&["A"]), &set(&["A"])).is_empty());
        assert!(diff_connections(&set(&[]), &set(&[])).is_empty());
    }

    #[test]
    fn connect_and_disconnect() {
        assert_eq!(diff_connections(&set(&[]), &set(&["A"])), vec![ev("A", true)]);
        assert_eq!(diff_connections(&set(&["A"]), &set(&[])), vec![ev("A", false)]);
    }

    #[test]
    fn swap_emits_disconnect_then_connect() {
        assert_eq!(
            diff_connections(&set(&["A"]), &set(&["B"])),
            vec![ev("A", false), ev("B", true)]
        );
    }

    #[test]
    fn unchanged_devices_are_ignored() {
        assert_eq!(
            diff_connections(&set(&["A", "B"]), &set(&["B", "C"])),
            vec![ev("A", false), ev("C", true)]
        );
    }
}
