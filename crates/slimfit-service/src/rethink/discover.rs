//! A passing scenario supplies the contract. Its production coverage supplies
//! the boundary. Neither the test name nor the code supplies blind prose.

use super::{Brief, Level, Scope, local};
use crate::config::{Config, SuiteConfig};
use crate::landing::Tree;
use crate::model::{Measurement, ReachTest};
use crate::preset::Preset;
use crate::tasks::Task;
use crate::{go_source, measure, python_source, rust_source};
use serde_json::json;
use std::collections::{BTreeMap, BTreeSet};

fn scenario(text: &str, line: u32) -> Option<Brief> {
    let before: Vec<_> = text.lines().take(line.checked_sub(1)? as usize).map(str::trim).collect();
    let mut lines = before.iter().rev().copied().skip_while(|l| rust_source::is_attribute(l));
    let mut clause = |prefix: &str| {
        let line = lines.next()?;
        let prose = line.strip_prefix("///").or_else(|| line.strip_prefix("//")).or_else(|| line.strip_prefix('#'))?;
        let value = prose.trim().strip_prefix(prefix)?.trim();
        // Reject obvious code and paths. The worker still checks the meaning.
        (value.split_whitespace().nth(1).is_some()
            && !value.contains(['`', '/', '\\', '_', '(', ')', '{', '}', '[', ']', ':', '=']))
        .then(|| value.to_string())
    };
    let preserve = clause("Then ")?;
    let problem = clause("When ")?;
    let constraints = clause("Given ")?;
    Some(Brief { problem, constraints, preserve })
}

fn candidate(tree: &Tree, suite: &SuiteConfig, test: &ReachTest, ran: &BTreeMap<String, Vec<u32>>) -> Option<Scope> {
    let src = test.source.as_ref()?;
    let preset = suite.preset;
    let text = local(tree, &src.file)?;
    let brief = scenario(&text, src.line)?;
    let body = measure::function_text(preset, &text, src.line)?;
    // Anchor the review at a function both named by the test and run by it.
    let name_of = match preset {
        Preset::Rust => rust_source::fn_name,
        Preset::Go => go_source::fn_name,
        Preset::Python => python_source::fn_name,
        _ => return None,
    };
    let mut calls = Vec::new();
    for (file, hits) in ran {
        let code = local(tree, file)?;
        for (i, line) in code.lines().enumerate() {
            let Some(name) = name_of(line) else { continue };
            let Some((at, _)) = body
                .match_indices(&format!("{name}("))
                .find(|(at, _)| !body[..*at].ends_with(|c: char| c.is_alphanumeric() || c == '_'))
            else {
                continue;
            };
            let start = i as u32 + 1;
            let Some(hit) = hits.iter().find(|&&l| l >= start) else { continue };
            if *hit == start
                || measure::function_text(preset, &code, start)
                    .is_some_and(|f| f.lines().count() > (*hit - start) as usize)
            {
                calls.push((at, format!("{file}:{start} {name}")));
            }
        }
    }
    let (_, interface) = calls.into_iter().min()?;
    Some(Scope {
        name: format!("{}::{}", suite.name, test.id()),
        interface,
        scope: if ran.len() == 1 { Level::Module } else { Level::Feature },
        files: ran.keys().chain([&src.file]).cloned().collect(),
        brief,
    })
}

pub(super) fn tasks(tree: &Tree, cfg: &Config, m: &Measurement, notes: &mut Vec<String>) -> Vec<Task> {
    let mut found = BTreeMap::new();
    let mut skipped = 0;
    for (suite, measured) in cfg.suites.iter().zip(&m.suites) {
        let Some((reach, lines)) = measured.reach.as_ref().and_then(|r| Some((r, r.lines.as_ref()?))) else {
            skipped += measured.tests.len();
            continue;
        };
        let passed: BTreeSet<_> = measured.tests.iter().filter(|t| t.passed).map(|t| &t.id).collect();
        for (test, ran) in reach.tests.iter().zip(lines) {
            let Some(scope) = passed.contains(&test.id()).then(|| candidate(tree, suite, test, ran)).flatten() else {
                skipped += 1;
                continue;
            };
            if cfg.rethink.iter().any(|s| {
                s.name.trim() == scope.name
                    || s.interface.trim() == scope.interface
                    || (!matches!(s.scope, Level::Repository) && ran.keys().all(|f| s.files.contains(f)))
            }) {
                continue;
            }
            let production: Vec<_> = ran.keys().collect();
            let why = json!({
                "suite": suite.name, "test": test.id(), "contract": test.source.as_ref().map(|s| &s.file),
                "production": production, "basis": "Passing Given/When/Then test, a named call and per-test production lines"
            });
            if let Ok(task) = scope.task(tree, cfg, Some(why)) {
                found.insert(scope.name, ((scope.interface, production), task));
            } else {
                skipped += 1;
            }
        }
    }
    if skipped > 0 {
        notes.push(format!("rethink: skipped {skipped} tests. Discovery needs a passing Given/When/Then scenario, local files, per-test lines and a matching call (see `slimfit help rethink`)"));
    }
    // Pick one scenario per interface and production boundary before
    // filtering out completed reviews, even across suites.
    let mut seen = BTreeSet::new();
    found.into_values().filter_map(|(key, task)| seen.insert(key).then_some(task)).collect()
}

#[cfg(test)]
#[test]
fn a_scenario_crosses_files_only_when_its_test_does() {
    use crate::model::TestSource;
    let dir = tempfile::tempdir().unwrap();
    let files = [
        (
            "test_buy.py",
            "# Given two items\n# When a buyer checks out\n# Then both prices count\ndef test_buy():\n    assert total() == 7",
        ),
        ("bill.py", "def total():\n    return price() + 2\ndef unused():\n    return 0"),
        ("item.py", "def price():\n    return 5"),
    ];
    for (file, code) in files {
        std::fs::write(dir.path().join(file), code).unwrap();
    }
    let tree = Tree::at(&dir.path().canonicalize().unwrap(), files.map(|(file, _)| file.to_string()).into());
    let cfg = Config::one("shop", Preset::Python);
    let test = ReachTest {
        binary: "test_buy".into(),
        name: "test_buy".into(),
        source: Some(TestSource { file: "test_buy.py".into(), line: 4, hash: String::new(), shape: None }),
    };
    let mut ran = BTreeMap::from([("bill.py".into(), vec![2]), ("item.py".into(), vec![2])]);
    let scope = candidate(&tree, &cfg.suites[0], &test, &ran).unwrap();
    assert!(matches!(scope.scope, Level::Feature));
    assert_eq!(scope.files, ["bill.py", "item.py", "test_buy.py"]);
    assert_eq!(scope.interface, "bill.py:1 total");
    ran.insert("bill.py".into(), vec![3]);
    assert!(candidate(&tree, &cfg.suites[0], &test, &ran).is_none());

    let cfg = Config::one("shop", Preset::Go);
    let go = "// Given two items\n// When a buyer checks out\n// Then both prices count\nfunc TestBuy(t *testing.T) {\n    Total()\n}";
    let source = TestSource { file: "bill_test.go".into(), line: 4, hash: String::new(), shape: None };
    let test = ReachTest { binary: "shop".into(), name: "TestBuy".into(), source: Some(source) };
    let ran = BTreeMap::from([("bill.go".into(), vec![2])]);
    std::fs::write(dir.path().join("bill.go"), "func Total() int {\n    return 7\n}").unwrap();
    let discover = |code| {
        std::fs::write(dir.path().join("bill_test.go"), code).unwrap();
        candidate(&tree, &cfg.suites[0], &test, &ran)
    };
    assert_eq!(discover(go.to_string()).unwrap().interface, "bill.go:1 Total");
    assert!(discover(go.replace("Total()", "SubTotal()")).is_none());
}
