//! What slimfit decides with no I/O, and each command as data (a `Request` and its `Answer`),
//! each function checked by Flux (`../../verify.sh`). The caller reads the world and passes in what it read.

// Flux's refinements of the standard library. Both are empty outside Flux.
extern crate flux_alloc;
extern crate flux_core;

mod request;

pub use request::*;

/// Whether a landing owes a growth record (ADR 0012): it is `held` to its records, adds
/// `growth` source lines net, more than `allowance`, and no record a reviewer other than its
/// author judged (`reviewed`). Shrinking or holding even never owes one, whatever the allowance.
#[flux_rs::sig(fn(held: bool, growth: i64, allowance: u64, reviewed: bool) -> bool[held && growth > allowance && !reviewed])]
pub fn growth_due(held: bool, growth: i64, allowance: u64, reviewed: bool) -> bool {
    if !held || reviewed || growth <= 0 {
        return false;
    }
    growth as u64 > allowance
}

#[cfg(test)]
mod tests {
    use super::growth_due;

    #[test]
    fn only_a_held_unreviewed_landing_past_its_allowance_owes_a_record() {
        assert!(growth_due(true, 51, 50, false));
        assert!(!growth_due(true, 50, 50, false), "at the allowance");
        assert!(!growth_due(true, -60, 50, false), "it shrank");
        assert!(!growth_due(false, 51, 50, false), "not held");
        assert!(!growth_due(true, 51, 50, true), "reviewed");
    }
}
