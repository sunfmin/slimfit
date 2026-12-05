//! What slimfit decides with no I/O, each function checked by Flux (`../../verify.sh`). The
//! binary crate reads the world and passes in what it read.

// Flux's refinements of the standard library. Both are empty outside Flux.
extern crate flux_alloc;
extern crate flux_core;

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
