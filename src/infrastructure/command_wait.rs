//! Command wait for rule watchers (organizer, auto-tag).
//!
//! While rules are active these loops also run timers (watcher health checks,
//! file stabilisation), so they wait for commands with a short timeout. With
//! no enabled rule there is nothing to time: blocking until the next command
//! keeps an idle app from waking the thread four times per second.

use std::sync::mpsc::{Receiver, RecvTimeoutError};
use std::time::Duration;

/// Tick of the rule loops while they have timers to run.
pub(crate) const ACTIVE_TICK: Duration = Duration::from_millis(250);

pub(crate) enum NextCommand<T> {
    Command(T),
    Tick,
    Disconnected,
}

/// Waits for the next command: bounded by [`ACTIVE_TICK`] while `dormant` is
/// false, unbounded while it is true. Shutdown is a command (or a dropped
/// sender), so a dormant loop still exits promptly.
pub(crate) fn next_command<T>(receiver: &Receiver<T>, dormant: bool) -> NextCommand<T> {
    if dormant {
        return match receiver.recv() {
            Ok(command) => NextCommand::Command(command),
            Err(_) => NextCommand::Disconnected,
        };
    }
    match receiver.recv_timeout(ACTIVE_TICK) {
        Ok(command) => NextCommand::Command(command),
        Err(RecvTimeoutError::Timeout) => NextCommand::Tick,
        Err(RecvTimeoutError::Disconnected) => NextCommand::Disconnected,
    }
}

/// A rule loop may sleep until the next command only when no rule is enabled,
/// nothing waits for stabilisation and the watcher already reflects the
/// current rules (so no folder handle stays open for disabled rules).
pub(crate) fn rule_loop_is_dormant(
    any_enabled_rule: bool,
    pending_is_empty: bool,
    watcher_reconciled: bool,
) -> bool {
    !any_enabled_rule && pending_is_empty && watcher_reconciled
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::time::Instant;

    #[test]
    fn active_loop_ticks_without_commands() {
        let (_sender, receiver) = std::sync::mpsc::channel::<u8>();
        let started = Instant::now();
        assert!(matches!(next_command(&receiver, false), NextCommand::Tick));
        assert!(started.elapsed() >= ACTIVE_TICK);
    }

    #[test]
    fn dormant_loop_sleeps_until_a_command_arrives() {
        let (sender, receiver) = std::sync::mpsc::channel::<u8>();
        let waiter = std::thread::spawn(move || {
            let started = Instant::now();
            let command = next_command(&receiver, true);
            (
                matches!(command, NextCommand::Command(7)),
                started.elapsed(),
            )
        });
        std::thread::sleep(ACTIVE_TICK * 3);
        sender.send(7).unwrap();
        let (got_command, waited) = waiter.join().unwrap();
        assert!(got_command);
        // An active wait returns after one tick; sleeping through two proves
        // the dormant wait does not tick (the thread starts after the sleep).
        assert!(waited >= ACTIVE_TICK * 2);
    }

    #[test]
    fn dormant_loop_exits_when_the_sender_is_dropped() {
        let (sender, receiver) = std::sync::mpsc::channel::<u8>();
        drop(sender);
        assert!(matches!(
            next_command(&receiver, true),
            NextCommand::Disconnected
        ));
    }

    #[test]
    fn only_a_fully_idle_rule_set_is_dormant() {
        assert!(rule_loop_is_dormant(false, true, true));
        assert!(!rule_loop_is_dormant(true, true, true));
        assert!(!rule_loop_is_dormant(false, false, true));
        assert!(!rule_loop_is_dormant(false, true, false));
    }
}
