//! The client's own streamer mode switch, which StreamerModeOnStream calls when your stream
//! starts or ends.
//!
//! Phoenix keeps streamer mode in its typed preferences (`platform::prefs::StreamerMode`, read by
//! `cx.new` in four places) and switches it with one free function, `set_streamer_mode(enabled:
//! bool, automatic: bool, cx: &mut App)`: the settings page's toggle, the keybind and the OBS
//! check all go through it. It writes the preference when it changes, shows or hides the notice,
//! refreshes the windows and sends the `streamer_mode_toggle` analytics event through a small
//! tracker (`track(analytics, enabled, automatic)`). The tracker has two callers: the setter, and
//! the branch it takes when a window is focused, which it calls with the same arguments. So:
//!
//! 1. the event builder is the one function that loads the exact name `"streamer_mode_toggle"`;
//! 2. the tracker is the builder's one caller;
//! 3. the setter is the one of the tracker's callers that calls the other.

use crate::{
    Found,
    index::{Index, Op},
};

/// The analytics event's name, as the builder loads it.
const EVENT: &[u8] = b"streamer_mode_toggle";

/// `set_streamer_mode(enabled, automatic, cx)`, the client's own setter.
pub fn set_streamer_mode(ix: &Index<'_>) -> Found<usize> {
    let mut builders: Vec<usize> = ix
        .text(EVENT)
        .into_iter()
        .flat_map(|hit| {
            ix.loaders(hit..hit + 1)
                .iter()
                .map(|f| f.start)
                .collect::<Vec<_>>()
        })
        .collect();
    builders.sort_unstable();
    builders.dedup();
    let [builder] = builders[..] else {
        return Err(format!(
            "streamer mode: {} builders of the `streamer_mode_toggle` event, not 1",
            builders.len()
        ));
    };
    let [tracker] = callers(ix, builder)[..] else {
        return Err(format!(
            "streamer mode: the event builder {builder:#x} has no single caller"
        ));
    };
    let setters = callers(ix, tracker);
    if setters.len() != 2 {
        return Err(format!(
            "streamer mode: the tracker {tracker:#x} has {} callers, not 2",
            setters.len()
        ));
    }
    one_that_calls_the_other(&setters, |from, to| calls(ix, from, to)).ok_or_else(|| {
        format!("streamer mode: neither caller of the tracker {tracker:#x} calls the other")
    })
}

/// The functions that call `callee`, by entry, each once.
fn callers(ix: &Index<'_>, callee: usize) -> Vec<usize> {
    let mut starts: Vec<usize> = ix
        .call_sites(callee)
        .into_iter()
        .filter_map(|site| ix.function(site).map(|f| f.start))
        .collect();
    starts.sort_unstable();
    starts.dedup();
    starts
}

/// Whether the function at `from` calls `to`.
fn calls(ix: &Index<'_>, from: usize, to: usize) -> bool {
    ix.function(from)
        .is_some_and(|f| f.steps().iter().any(|step| step.op == Op::Call(to)))
}

/// The one of `funcs` that calls another of them, when exactly one does.
fn one_that_calls_the_other(
    funcs: &[usize],
    calls: impl Fn(usize, usize) -> bool,
) -> Option<usize> {
    let mut outer = funcs
        .iter()
        .copied()
        .filter(|&f| funcs.iter().any(|&g| g != f && calls(f, g)));
    let first = outer.next()?;
    outer.next().is_none().then_some(first)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_setter_is_the_caller_that_calls_the_other() {
        let calls = |from: usize, to: usize| (from, to) == (0x10, 0x20);
        assert_eq!(one_that_calls_the_other(&[0x10, 0x20], calls), Some(0x10));
        assert_eq!(one_that_calls_the_other(&[0x20, 0x10], calls), Some(0x10));
    }

    #[test]
    fn no_setter_when_neither_or_both_call_the_other() {
        assert_eq!(one_that_calls_the_other(&[0x10, 0x20], |_, _| false), None);
        assert_eq!(one_that_calls_the_other(&[0x10, 0x20], |f, t| f != t), None);
    }
}
