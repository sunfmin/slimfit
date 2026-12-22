//! What the test run said of each failing test, as `check` prints it on
//! stderr: the caller's own log keeps it once `.slimfit/out/` is rewritten.

use crate::model::SuiteMeasurement;

/// The most bytes kept of what one failing test said.
pub const PER_TEST: usize = 4096;
/// The most bytes printed of them all.
pub const IN_ALL: usize = 32768;

/// `said` within [`PER_TEST`]: its start and its end, where a report puts
/// the assertion, around how much was cut.
pub fn clip(said: &str) -> String {
    let said = said.trim_matches('\n').trim_end();
    if said.len() <= PER_TEST {
        return said.into();
    }
    let head = &said[..said.floor_char_boundary(PER_TEST / 2)];
    let tail = &said[said.ceil_char_boundary(said.len() - PER_TEST / 2)..];
    format!("{head}\n[slimfit: {} bytes cut]\n{tail}", said.len() - head.len() - tail.len())
}

/// Each failing test under its suite and name, with what it said, while
/// they fit in [`IN_ALL`]; then how many did not. Empty when none fails.
pub fn said(suites: &[SuiteMeasurement]) -> String {
    let (mut out, mut left) = (String::new(), 0);
    for (suite, test) in suites.iter().flat_map(|s| s.tests.iter().filter(|t| !t.passed).map(|t| (&s.suite, t))) {
        let mut entry = format!("slimfit: {suite}: {} failed", test.id);
        entry += if test.said.is_empty() { "; its report does not say why\n" } else { ":\n" };
        for line in test.said.lines() {
            entry += &format!("  {line}\n");
        }
        if out.len() + entry.len() <= IN_ALL {
            out += &entry;
        } else {
            left += 1;
        }
    }
    if left > 0 {
        out +=
            &format!("slimfit: {left} more failing test(s) cut: what is printed of them all ends at {IN_ALL} bytes\n");
    }
    out
}

#[cfg(test)]
mod t {
    use super::*;
    use crate::model::TestCase;

    fn suite(tests: Vec<TestCase>) -> SuiteMeasurement {
        SuiteMeasurement { suite: "s".into(), tests, ..Default::default() }
    }

    fn failing(id: String, said: &str) -> TestCase {
        TestCase { id, seconds: 0.0, passed: false, said: clip(said), cpu: 0.0 }
    }

    /// A long output keeps its start and its end, cut between characters.
    #[test]
    fn one_long_output_is_cut_in_its_middle() {
        assert_eq!(clip("\n  short\n\n"), "  short");
        let long = format!("first: {} last", "é".repeat(10_000));
        let cut = clip(&long);
        assert!(cut.starts_with("first: é") && cut.ends_with("é last"), "{cut}");
        // 20012 bytes: 2048 kept of each end would split a character, so 2047 are.
        assert!(cut.contains("\n[slimfit: 15918 bytes cut]\n"), "{cut}");
    }

    /// Past the bound the tests left are counted, one that is short is
    /// still printed, and a passing one never is.
    #[test]
    fn many_failing_tests_stay_within_the_bound() {
        let long = "x".repeat(4000);
        let mut tests: Vec<_> = (0..20).map(|i| failing(format!("t{i}"), &long)).collect();
        tests.push(failing("mute".into(), ""));
        tests.push(TestCase { passed: true, ..failing("fine".into(), "") });
        let out = said(&[suite(tests)]);
        // Each long one takes 4026 or 4027 bytes: eight fit.
        assert!(out.len() < IN_ALL + 200, "{}", out.len());
        assert_eq!(out.matches("xxx\n").count(), 8);
        assert!(out.contains("slimfit: s: mute failed; its report does not say why\n"), "{out}");
        assert!(
            out.ends_with("slimfit: 12 more failing test(s) cut: what is printed of them all ends at 32768 bytes\n")
        );
        assert!(!out.contains("fine"), "{out}");
        assert_eq!(said(&[suite(vec![TestCase { passed: true, ..failing("fine".into(), "") }])]), "");
    }
}
