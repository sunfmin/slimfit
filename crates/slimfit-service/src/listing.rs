//! The change's candidates as the picker reads them: each
//! removed test named once, in a table per suite the candidates refer to
//! by index; and, over [`BUDGET`], grouped per function, those on the lines
//! the change adds first, with the way to list one function in full.

use std::collections::BTreeMap;

use serde::Serialize;

use crate::model::Candidate;

/// The most bytes a listing answers in full; past it, it is grouped per
/// function. A picker reads the listing with the diff in one prompt: a real
/// listing of 2.2 MB was about a million tokens, past what it reads.
pub const BUDGET: usize = 200_000;

/// The candidates a grouped listing spells out per function, unless more of
/// them are on added lines.
pub const EXAMPLES: usize = 3;

/// How the listing of one function's mutants in full is asked for.
pub const EXPAND: &str = "slimfit check --mutants --function '<file>: <function>'";

/// What a listing answers, per suite.
#[derive(Debug, Default, Serialize, PartialEq)]
pub struct Listing<'a> {
    /// Each removed test that ran a candidate's line, once (`file:line:
    /// name`, where the change starts): what `removed` indexes.
    pub removed_tests: BTreeMap<String, Vec<String>>,
    /// The candidates: all of them, or, grouped, as many as fit the budget,
    /// those on added lines first.
    pub candidates: BTreeMap<String, Vec<Entry<'a>>>,
    /// Grouped only: the functions holding candidates, as many as fit.
    #[serde(skip_serializing_if = "BTreeMap::is_empty")]
    pub functions: BTreeMap<String, Vec<Function<'a>>>,
    /// Grouped only: what of the functions did not fit, when any did not.
    #[serde(skip_serializing_if = "BTreeMap::is_empty")]
    pub left_out: BTreeMap<String, LeftOut>,
    /// Whether `--function` named the functions listed.
    #[serde(skip)]
    pub named: bool,
}

/// A candidate as listed.
#[derive(Debug, Clone, Serialize, PartialEq)]
pub struct Entry<'a> {
    #[serde(flatten)]
    pub candidate: &'a Candidate,
    /// The removed tests that ran its lines, as indexes into its suite's
    /// `removed_tests`; none for a mutant of added lines alone.
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub removed: Vec<usize>,
}

/// The candidates of one function, in a grouped listing.
#[derive(Debug, Default, Serialize, PartialEq)]
pub struct Function<'a> {
    pub file: &'a str,
    pub function: &'a str,
    /// How many candidates it holds.
    pub mutants: usize,
    /// How many of them are on lines the change adds.
    #[serde(skip_serializing_if = "is_zero")]
    pub added: usize,
    /// The removed tests that ran any of them, as `removed` indexes.
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub removed: Vec<usize>,
}

fn is_zero(n: &usize) -> bool {
    *n == 0
}

/// The functions a grouped listing has no room to name.
#[derive(Debug, Default, Serialize, PartialEq)]
pub struct LeftOut {
    pub functions: usize,
    /// How many candidates they hold.
    pub mutants: usize,
}

/// What a listing's candidate prints, as the command pages name it.
pub const ENTRY_HELP: &str = "each with `name` (what a pick names), `file`, `line`, `function`, \
     `replacement` (the code it puts in), `added` (true on a line the change adds, else absent) and, on lines a test the change removes ran, `removed` (those tests, as \
     indexes into the suite's table of them)";

/// What a grouped listing's function prints.
pub const FUNCTION_HELP: &str = "each with `file`, `function`, `mutants` (how many it holds), `added` (how many of \
     them are on lines the change adds, absent when none) and `removed` (the removed tests that ran any of them, as indexes)";

/// What a grouped listing says of the functions it does not name.
pub const LEFT_OUT_HELP: &str = "`functions` (how many it has no room to name) and `mutants` (how many those hold)";

/// The listing of `candidates` per suite; `removed`, the tests the change
/// removes per suite, lead the table, in their order. With `functions`
/// (each `<file>: <function>`), only theirs, in full; else grouped when the
/// full listing passes [`BUDGET`], with the `beside` bytes the answer holds
/// besides it and its `next`.
pub fn of<'a>(
    candidates: &'a BTreeMap<String, Vec<Candidate>>,
    removed: &BTreeMap<String, Vec<String>>,
    functions: &[String],
    beside: usize,
) -> Listing<'a> {
    let mut listing = Listing { named: !functions.is_empty(), ..Default::default() };
    let wanted = |c: &&Candidate| functions.is_empty() || functions.iter().any(|f| within(c, f));
    for (suite, listed) in candidates {
        let table = listing.removed_tests.entry(suite.clone()).or_default();
        table.extend(removed.get(suite).into_iter().flatten().cloned());
        let entries =
            listed.iter().filter(wanted).map(|c| Entry { candidate: c, removed: indexes(table, &c.removed_tests) });
        listing.candidates.insert(suite.clone(), entries.collect());
    }
    let room = (BUDGET - NEXT).saturating_sub(beside);
    if !functions.is_empty() || size(&listing) <= room {
        return listing;
    }
    // What the budget is spent on, in order, until an item does not fit: each
    // suite's first function and candidate, listed whatever the budget, so it
    // always names one to pick; then what is on added lines, before what only
    // a removed test ran; in each, the functions' names before their
    // candidates, a round of one per function at a time.
    let mut queue = Vec::new();
    for (at, (suite, entries)) in listing.candidates.iter_mut().enumerate() {
        let groups = grouped(std::mem::take(entries));
        listing.functions.insert(suite.clone(), vec![]);
        let all = LeftOut { functions: groups.len(), mutants: groups.iter().map(|(f, _)| f.mutants).sum() };
        listing.left_out.insert(suite.clone(), all);
        for (i, (function, entries)) in groups.into_iter().enumerate() {
            queue.push(((i > 0, function.added == 0, false, i, at, 0), suite.clone(), Item::Function(function)));
            for (round, e) in entries.into_iter().enumerate() {
                let added = e.candidate.added;
                if added || round < EXAMPLES {
                    let key = ((i, round) != (0, 0), !added, true, round, at, i);
                    queue.push((key, suite.clone(), Item::Candidate(e)));
                }
            }
        }
    }
    queue.sort_by_key(|(key, ..)| *key);
    // Each suite's two lists close on a line of their own.
    let mut used = size(&listing) + 2 * "    ".len() * candidates.len();
    for ((may_wait, ..), suite, item) in queue {
        used += cost(&item);
        if used > room && may_wait {
            break;
        }
        match item {
            Item::Function(f) => {
                let left = listing.left_out.get_mut(&suite).unwrap();
                left.functions -= 1;
                left.mutants -= f.mutants;
                listing.functions.get_mut(&suite).unwrap().push(f);
            }
            Item::Candidate(e) => listing.candidates.get_mut(&suite).unwrap().push(e),
        }
    }
    listing.left_out.retain(|_, left| left.functions > 0);
    for (suite, spelled) in listing.candidates.iter_mut() {
        let fs = &listing.functions[suite];
        spelled
            .sort_by_key(|e| fs.iter().position(|f| f.file == e.candidate.file && f.function == e.candidate.function));
    }
    listing
}

/// What a grouped listing spends its budget on, a function's name or a candidate.
#[derive(Serialize)]
#[serde(untagged)]
enum Item<'a> {
    Function(Function<'a>),
    Candidate(Entry<'a>),
}

/// `entries` by function, those on added lines first, among the functions
/// and in each.
fn grouped(entries: Vec<Entry>) -> Vec<(Function, Vec<Entry>)> {
    let mut groups: Vec<(Function, Vec<Entry>)> = Vec::new();
    for e in entries {
        let c = e.candidate;
        let at = groups.iter().position(|(f, _)| f.file == c.file && f.function == c.function).unwrap_or_else(|| {
            groups.push((Function { file: &c.file, function: &c.function, ..Default::default() }, vec![]));
            groups.len() - 1
        });
        let (f, of_it) = &mut groups[at];
        f.mutants += 1;
        f.added += usize::from(c.added);
        f.removed.extend(&e.removed);
        of_it.push(e);
    }
    for (f, of_it) in &mut groups {
        f.removed.sort_unstable();
        f.removed.dedup();
        of_it.sort_by_key(|e| !e.candidate.added);
    }
    groups.sort_by_key(|(f, _)| f.added == 0);
    groups
}

/// The bytes `item` adds to a listing, as an element of a suite's list.
fn cost(item: &impl Serialize) -> usize {
    let text = serde_json::to_string_pretty(item).unwrap_or_default();
    text.len() + text.lines().count() * "      ".len() + ",\n".len()
}

impl Listing<'_> {
    /// The answer's `next`: with no candidate, what that means (in the
    /// functions named, or in the change); else how to have them picked,
    /// after how to read the listing when it is grouped. `owed`: whether
    /// the change still owes a record of its mutants.
    pub fn next(&self, owed: bool) -> String {
        let none = self.candidates.values().all(Vec::is_empty);
        let then = if none && self.named {
            "no candidate in those functions: name each as a grouped listing's `functions` does, `<file>: <function>`"
        } else if none && !owed {
            "no mutant of the change to pick, and no record owed: `slimfit check`"
        } else if none {
            "no mutant of the change to pick, but a record is owed (`landing` names removed tests, or `notes` mutants \
             left out): use `ringmaster start` for a second agent to say why. Run `slimfit record-mutants --no-mutants \"<its why>\" --picker <its id> --author <yours>`, then \
             commit .slimfit/"
        } else {
            "ask a second agent to pick with `ringmaster start`. Give it only the goal (`slimfit help picker`), the diff \
             and this listing (`removed_tests`, `candidates`). Run its picks outside the gate with \
             `nice -n 19 slimfit check --mutants <name>... --why <why>...`, then \
             `slimfit record-mutants --picker <its id> --author <yours>`. When it finds \
             none worth running, `slimfit record-mutants --no-mutants \"<its why>\" --picker <its id> --author <yours>`"
        };
        match self.functions.is_empty() {
            true => then.to_string(),
            false => format!(
                "the listing passes {BUDGET} bytes, so it is grouped per function (`functions`), as the budget allows: \
                 first the candidates on lines the change adds (`added`), then up to {EXAMPLES} of each function only \
                 a removed test ran; `left_out` counts the functions not named. `{EXPAND}` lists one function's in \
                 full, named here or not, and any of them may be picked. Then {then}"
            ),
        }
    }

    /// `suite`'s part of the listing, as a pick-mutants task's evidence
    /// holds it: `removed_tests`, `candidates` and, grouped, `functions` and `left_out`.
    pub fn of_suite(mut self, suite: &str) -> serde_json::Value {
        let mut part = serde_json::json!({
            "removed_tests": self.removed_tests.remove(suite).unwrap_or_default(),
            "candidates": self.candidates.remove(suite).unwrap_or_default(),
        });
        if let Some(functions) = self.functions.remove(suite) {
            part["functions"] = serde_json::json!(functions);
        }
        if let Some(left_out) = self.left_out.remove(suite) {
            part["left_out"] = serde_json::json!(left_out);
        }
        part
    }
}

/// The bytes left of [`BUDGET`] for the rest of the answer (`next`).
const NEXT: usize = 2_000;

/// Whether `c` is in the function `key` names (`<file>: <function>`).
fn within(c: &Candidate, key: &str) -> bool {
    key.split_once(": ").is_some_and(|(file, function)| c.file == file && c.function == function)
}

/// `tests`' places in `table`, each added to it at its end when not there.
fn indexes(table: &mut Vec<String>, tests: &[String]) -> Vec<usize> {
    let at = |table: &mut Vec<String>, t: &String| match table.iter().position(|x| x == t) {
        Some(i) => i,
        None => {
            table.push(t.clone());
            table.len() - 1
        }
    };
    tests.iter().map(|t| at(table, t)).collect()
}

/// The bytes `answer` takes, printed as slimfit prints its answers.
pub fn size(answer: &impl Serialize) -> usize {
    serde_json::to_string_pretty(answer).map_or(0, |t| t.len())
}

#[cfg(test)]
mod tests {
    use super::*;

    /// `n` candidates of one function of `file`, each on a line all of
    /// `tests` ran.
    fn many(file: &str, function: &str, n: usize, tests: &[String]) -> Vec<Candidate> {
        let c = |i: usize| Candidate {
            name: format!("{file}:{i}:5: replace a long expression of the kind a tool names with another {i}"),
            file: file.into(),
            line: i as u32,
            function: function.into(),
            replacement: "Default::default()".into(),
            removed_tests: tests.to_vec(),
            ..Default::default()
        };
        (1..=n).map(c).collect()
    }

    /// The shape of a real listing: thousands of mutants on lines dozens of removed
    /// tests ran. Each removed test appears once; over the budget the answer
    /// is grouped per function, and names how to list one in full.
    #[test]
    fn a_large_change_names_each_removed_test_once_and_groups_past_the_budget() {
        let tests: Vec<String> = (0..60).map(|i| format!("src/sched/tests.rs:{i}: removed_test_{i}")).collect();
        let mut listed: Vec<Candidate> = Vec::new();
        for f in 0..120 {
            listed.extend(many(&format!("src/m{f}.rs"), &format!("Thing::f{f}"), 20, &tests));
        }
        // Namesakes: one function's name in two files, two functions in one file.
        listed.extend(many("src/m0.rs", "Thing::other", 2, &[]));
        listed.extend(many("src/n.rs", "Thing::f0", 4, &[]));
        // One function past the budget alone.
        listed.extend(many("src/big.rs", "big", 2_000, &tests));
        let candidates = BTreeMap::from([("rust".to_string(), listed)]);
        let removed = BTreeMap::from([("rust".to_string(), vec![tests[3].clone()])]);
        let listing = of(&candidates, &removed, &[], 0);
        let text = serde_json::to_string_pretty(&listing).unwrap();
        assert!(text.len() <= BUDGET - NEXT, "{}", text.len());
        for t in &tests {
            assert_eq!(text.matches(&format!("\"{t}\"")).count(), 1, "{t}");
        }
        assert_eq!(listing.removed_tests["rust"][0], tests[3], "the change's removed tests lead the table");
        let functions = &listing.functions["rust"];
        let counts: Vec<(&str, &str, usize)> = functions.iter().map(|f| (f.file, f.function, f.mutants)).collect();
        assert_eq!(counts.len(), 123);
        assert_eq!(counts[..1], [("src/m0.rs", "Thing::f0", 20)]);
        assert_eq!(
            counts[120..],
            [("src/m0.rs", "Thing::other", 2), ("src/n.rs", "Thing::f0", 4), ("src/big.rs", "big", 2_000)]
        );
        assert_eq!((functions[0].removed.len(), &functions[121].removed[..]), (60, &[][..]));
        // The budget left is spent a round at a time, in order, until an example does not fit.
        let spelled = |f: &Function| {
            let of_it = |e: &&Entry| e.candidate.file == f.file && e.candidate.function == f.function;
            listing.candidates["rust"].iter().filter(of_it).count()
        };
        let per: Vec<usize> = functions.iter().map(spelled).collect();
        let firsts = per.iter().take_while(|&&n| n == 1).count();
        assert!(firsts > 1 && per[firsts..].iter().all(|&n| n == 0), "{per:?}");
        // As full as the budget holds: the next example would not fit.
        let next = candidates["rust"].iter().find(|c| c.file == functions[firsts].file).unwrap();
        let mut more = listing;
        more.candidates.get_mut("rust").unwrap().push(Entry { candidate: next, removed: (0..60).collect() });
        assert!(size(&more) > BUDGET - NEXT, "{}", size(&more));
        // Few functions, many mutants each: room for every round.
        let deep: Vec<Candidate> = (0..3).flat_map(|f| many(&format!("src/d{f}.rs"), "f", 2_000, &[])).collect();
        let deep = BTreeMap::from([("rust".to_string(), deep)]);
        let listing = of(&deep, &BTreeMap::new(), &[], 0);
        assert_eq!((listing.functions["rust"].len(), listing.candidates["rust"].len()), (3, 3 * EXAMPLES));
        assert!(listing.left_out.is_empty(), "every function is named");
        let then = listing.next(true);
        assert!(then.starts_with(&format!("the listing passes {BUDGET} bytes, so it is grouped")), "{then}");
        assert!(then.contains(EXPAND) && then.contains("Then ask a second agent to pick"), "{then}");
        let part = listing.of_suite("rust");
        assert_eq!(
            (part["functions"].as_array().map(Vec::len), part["candidates"].as_array().map(Vec::len)),
            (Some(3), Some(9))
        );
        // Grouped past the budget with the functions alone: named as they fit, in turn over the
        // suites, the rest counted, and each suite still spells out its first.
        let mut wide: Vec<Candidate> = Vec::new();
        for f in 0..2_200 {
            wide.extend(many(&format!("src/w{f}.rs"), "f", 2, &[]));
        }
        let wide = BTreeMap::from([("go".to_string(), wide.clone()), ("rust".to_string(), wide)]);
        let listing = of(&wide, &BTreeMap::new(), &[], 0);
        for suite in ["go", "rust"] {
            let spelled: Vec<&str> = listing.candidates[suite].iter().map(|e| e.candidate.name.as_str()).collect();
            assert_eq!(spelled, [wide[suite][0].name.as_str()]);
            let (named, left) = (listing.functions[suite].len(), &listing.left_out[suite]);
            assert!(named > 500 && named.abs_diff(listing.functions["go"].len()) <= 1, "{suite}: {named}");
            assert_eq!((named + left.functions, left.mutants), (2_200, 2 * left.functions));
        }
        // An answer that fills the room to the byte fits; with one byte less, one function fewer is named.
        let named = |less: usize| -> usize {
            let beside = BUDGET - NEXT - size(&listing) + less;
            of(&wide, &BTreeMap::new(), &[], beside).functions.values().map(Vec::len).sum()
        };
        assert_eq!((named(0), named(1)), (listing.functions.values().map(Vec::len).sum(), named(0) - 1));
        // No room at all: each suite still names its first function, and spells out its first candidate.
        let least = of(&wide, &BTreeMap::new(), &[], BUDGET);
        let counts = ["go", "rust"].map(|s| (least.functions[s].len(), least.candidates[s].len()));
        assert_eq!(counts, [(1, 1); 2]);
        // One function's whole listing, as `--function` asks it: every candidate, in full, past the budget too.
        let full = of(&candidates, &BTreeMap::new(), &["src/big.rs: big".to_string()], 0);
        assert_eq!((full.candidates["rust"].len(), full.functions.is_empty()), (2_000, true));
        assert!(size(&full) > BUDGET);
        assert_eq!(full.candidates["rust"][19].removed, (0..60).collect::<Vec<_>>());
        let named = |key: &str| {
            let one = of(&candidates, &BTreeMap::new(), &[key.to_string()], 0);
            one.candidates["rust"]
                .iter()
                .map(|e| (e.candidate.file.clone(), e.candidate.function.clone()))
                .collect::<std::collections::BTreeSet<_>>()
        };
        let at = |f: &str, g: &str| std::collections::BTreeSet::from([(f.to_string(), g.to_string())]);
        assert_eq!(named("src/m0.rs: Thing::f0"), at("src/m0.rs", "Thing::f0"));
        assert_eq!(named("src/n.rs: Thing::f0"), at("src/n.rs", "Thing::f0"));
        assert!(named("src/m0.rs: nothing").is_empty());
    }

    /// A few added lines, and a removed test that ran more functions than the
    /// budget holds, their file listed first: the added lines' candidates are
    /// all spelled out and marked, before the rest, and what the rest has no
    /// room for is counted, in an answer that keeps to the budget.
    #[test]
    fn a_grouped_listing_spends_its_budget_on_added_lines_first() {
        let tests = vec!["src/tests.rs:1: ran_widely".to_string()];
        let mut listed: Vec<Candidate> = Vec::new();
        for f in 0..3_000 {
            listed.extend(many("src/a.rs", &format!("ran::f{f}"), 2, &tests));
        }
        // An edited function: the removed test ran all of it, the change adds its last lines.
        let mut edited = many("src/z.rs", "edited", 9, &tests);
        edited[2..].iter_mut().for_each(|c| c.added = true);
        listed.extend(edited);
        let candidates = BTreeMap::from([("rust".to_string(), listed)]);
        let beside = 5_000;
        let listing = of(&candidates, &BTreeMap::new(), &[], beside);
        let spelled: Vec<(u32, bool)> =
            listing.candidates["rust"].iter().map(|e| (e.candidate.line, e.candidate.added)).collect();
        assert_eq!(spelled, (3..=9).map(|line| (line, true)).collect::<Vec<_>>());
        let functions = &listing.functions["rust"];
        assert_eq!((functions[0].function, functions[0].mutants, functions[0].added), ("edited", 9, 7));
        assert!(functions.len() > 500 && functions[1..].iter().all(|f| f.added == 0));
        let unnamed = 3_001 - functions.len();
        assert_eq!(listing.left_out["rust"], LeftOut { functions: unnamed, mutants: 2 * unnamed });
        let whole = size(&listing) + beside + listing.next(true).len();
        assert!((BUDGET - NEXT..=BUDGET).contains(&whole), "{whole}");
        let part = listing.of_suite("rust");
        assert_eq!(part["left_out"]["functions"], unnamed);
        assert_eq!([0, 1].map(|i| part["functions"][i].get("added").is_some()), [true, false]);
        // More on added lines than fits: every function is named, and the candidates fill what is left in turn.
        let mut edited: Vec<Candidate> = (0..3).flat_map(|f| many(&format!("src/e{f}.rs"), "f", 2_000, &[])).collect();
        edited.iter_mut().for_each(|c| c.added = true);
        let edited = BTreeMap::from([("rust".to_string(), edited)]);
        let listing = of(&edited, &BTreeMap::new(), &[], 0);
        let of_file = |f: &Function| listing.candidates["rust"].iter().filter(|e| e.candidate.file == f.file).count();
        let per: Vec<usize> = listing.functions["rust"].iter().map(of_file).collect();
        assert!(per.len() == 3 && per[2] > EXAMPLES && per[0] - per[2] <= 1, "{per:?}");
    }

    /// A listing within the budget is answered whole, each candidate with
    /// the indexes of the removed tests that ran it.
    #[test]
    fn a_small_listing_is_whole() {
        let tests = vec!["t.rs:1: a".to_string(), "t.rs:9: b".to_string()];
        let mut listed = many("src/a.rs", "f", 2, &tests[1..]);
        listed.extend(many("src/b.rs", "g", 1, &[]));
        let candidates = BTreeMap::from([("rust".to_string(), listed)]);
        let listing = of(&candidates, &BTreeMap::from([("rust".to_string(), tests.clone())]), &[], 0);
        assert!(listing.functions.is_empty());
        assert!(listing.next(true).starts_with("ask a second agent to pick with `ringmaster start`"));
        assert!(listing.next(true).contains("nice -n 19 slimfit check --mutants <name>... --why <why>..."));
        let none = |functions: &[String]| of(&candidates, &BTreeMap::new(), functions, 0).next(true);
        assert!(none(&["src/c.rs: h".to_string()]).starts_with("no candidate in those functions"));
        let empty = BTreeMap::from([("rust".to_string(), vec![])]);
        let next = |owed| of(&empty, &BTreeMap::new(), &[], 0).next(owed);
        assert!(next(true).contains("record-mutants --no-mutants"));
        assert_eq!(next(false), "no mutant of the change to pick, and no record owed: `slimfit check`");
        let removed: Vec<&[usize]> = listing.candidates["rust"].iter().map(|e| &e.removed[..]).collect();
        assert_eq!(removed, [&[1][..], &[1], &[]]);
        assert_eq!(listing.removed_tests["rust"], tests);
        let part = listing.of_suite("rust");
        assert_eq!((&part["removed_tests"], part.get("functions")), (&serde_json::json!(tests), None));
    }
}
