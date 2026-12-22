use super::TestsFormat;
use super::xml::{Node, walk};
use crate::failures::clip;
use crate::model::TestCase;
use anyhow::{Context, Result};
use std::collections::BTreeMap;

pub fn read(format: TestsFormat, texts: &[String]) -> Result<Vec<TestCase>> {
    let mut out = Vec::new();
    for t in texts {
        match format {
            TestsFormat::Junit => out.extend(junit(t)?.into_iter().map(TestCase::from)),
            TestsFormat::GoTestJson => go_test_json(t, &mut out)?,
            TestsFormat::MoonTest => out.extend(moon_tests(t).map(|(test, _)| test)),
            TestsFormat::XcresultTests => xcresult_tests(t, &mut out)?,
        }
    }
    for t in &mut out {
        t.said = if t.passed { String::new() } else { clip(&t.said) };
    }
    Ok(out)
}

/// A test case a JUnit report names: nextest's `class` is its test binary.
#[derive(Debug)]
pub struct JunitCase {
    pub class: String,
    pub name: String,
    pub seconds: f64,
    pub passed: bool,
    /// What it holds of the test's run: the failure's message and text,
    /// then the output captured, each unless what is before it says it too.
    pub said: String,
}

impl JunitCase {
    fn say(&mut self, words: &str) {
        let words = words.trim_matches('\n').trim_end();
        if !self.said.contains(words) {
            self.said += if self.said.is_empty() { "" } else { "\n" };
            self.said += words;
        }
    }
}

impl From<JunitCase> for TestCase {
    fn from(c: JunitCase) -> Self {
        let id = if c.class.is_empty() { c.name } else { format!("{}::{}", c.class, c.name) };
        TestCase { id, seconds: c.seconds, passed: c.passed, said: c.said, cpu: 0.0 }
    }
}

/// Skipped test cases are left out: they neither cost time nor test anything.
pub fn junit(text: &str) -> Result<Vec<JunitCase>> {
    let mut out = Vec::new();
    let mut current: Option<(JunitCase, bool)> = None;
    // The text since the last element started, and a failure's `message`.
    let (mut message, mut words) = (String::new(), String::new());
    walk(text, |node| {
        if let Node::Open { .. } = node {
            words.clear();
        }
        match node {
            Node::Open { name, attrs } if name == "testcase" => {
                let attr = |k: &str| attrs.get(k).cloned().unwrap_or_default();
                let seconds = attrs.get("time").and_then(|t| t.replace(',', "").parse().ok()).unwrap_or(0.0);
                let (class, name) = (attr("classname"), attr("name"));
                current = Some((JunitCase { class, name, seconds, passed: true, said: String::new() }, false));
            }
            Node::Open { name, attrs } if name == "failure" || name == "error" => {
                if let Some((t, _)) = current.as_mut() {
                    t.passed = false;
                }
                message = attrs.get("message").cloned().unwrap_or_default();
            }
            Node::Text(t) => words += &t,
            Node::Close(name) if ["failure", "error", "system-out", "system-err"].contains(&name.as_str()) => {
                let (message, words) = (std::mem::take(&mut message), std::mem::take(&mut words));
                if let Some((t, _)) = current.as_mut() {
                    if !words.contains(message.trim()) {
                        t.say(&message);
                    }
                    t.say(&words);
                }
            }
            Node::Open { name, .. } if name == "skipped" => {
                if let Some((_, skipped)) = current.as_mut() {
                    *skipped = true;
                }
            }
            Node::Close(name) if name == "testcase" => {
                if let Some((t, skipped)) = current.take()
                    && !skipped
                {
                    out.push(t);
                }
            }
            _ => {}
        }
    })?;
    Ok(out)
}

/// Top-level tests only: a subtest's time is already inside its parent's,
/// and what a failing one said is its parent's words too.
fn go_test_json(text: &str, out: &mut Vec<TestCase>) -> Result<()> {
    #[derive(serde::Deserialize)]
    struct Event {
        #[serde(rename = "Action")]
        action: String,
        #[serde(rename = "Package", default)]
        package: String,
        #[serde(rename = "Test")]
        test: Option<String>,
        #[serde(rename = "Elapsed")]
        elapsed: Option<f64>,
        #[serde(rename = "Output", default)]
        output: String,
    }
    // What each test and subtest said, until it passes.
    let mut said: BTreeMap<(String, String), String> = BTreeMap::new();
    let mut seen = BTreeMap::new();
    for line in text.lines().filter(|l| l.starts_with('{')) {
        let e: Event = serde_json::from_str(line).with_context(|| format!("go test -json line: {line}"))?;
        let Some(test) = e.test else { continue };
        let ran = (e.package, test);
        match e.action.as_str() {
            // `=== RUN`, `=== PAUSE`: the runner's own.
            "output" if !e.output.starts_with("=== ") => {
                *said.entry(ran).or_default() += &e.output;
                continue;
            }
            "pass" | "skip" => _ = said.remove(&ran),
            "fail" => {}
            _ => continue,
        }
        let (package, test) = ran;
        if test.contains('/') || e.action == "skip" {
            continue;
        }
        let (id, sub) = (format!("{package}::{test}"), format!("{test}/"));
        let passed = e.action == "pass";
        let words = said.iter().filter(|((p, t), _)| *p == package && (*t == test || t.starts_with(&sub)));
        let said = words.map(|(_, w)| w.as_str()).collect();
        let seconds = e.elapsed.unwrap_or(0.0);
        seen.insert(id.clone(), TestCase { id, seconds, passed, said, cpu: 0.0 });
    }
    out.extend(seen.into_values());
    Ok(())
}

/// Each test case under its bundle, skipped ones left out; an expected
/// failure (`XCTExpectFailure`) passes. A test case's children (its runs,
/// arguments, failures) are part of it.
fn xcresult_tests(text: &str, out: &mut Vec<TestCase>) -> Result<()> {
    #[derive(serde::Deserialize)]
    struct Report {
        #[serde(rename = "testNodes")]
        nodes: Vec<Node>,
    }
    #[derive(serde::Deserialize)]
    struct Node {
        name: String,
        #[serde(rename = "nodeType")]
        kind: String,
        #[serde(rename = "nodeIdentifier")]
        identifier: Option<String>,
        #[serde(rename = "durationInSeconds")]
        seconds: Option<f64>,
        result: Option<String>,
        #[serde(default)]
        children: Vec<Node>,
    }
    /// The messages of the failures under a test case: its runs' and its arguments' too.
    fn failures(nodes: &[Node]) -> String {
        let own = |n: &Node| if n.kind == "Failure Message" { format!("{}\n", n.name) } else { String::new() };
        nodes.iter().map(|n| own(n) + &failures(&n.children)).collect()
    }
    fn walk(nodes: &[Node], bundle: &str, out: &mut Vec<TestCase>) {
        for n in nodes {
            match n.kind.as_str() {
                "Test Case" => {
                    let result = n.result.as_deref().unwrap_or_default();
                    if result == "Skipped" {
                        continue;
                    }
                    let passed = result == "Passed" || result == "Expected Failure";
                    let id = format!("{bundle}/{}", n.identifier.as_deref().unwrap_or(&n.name));
                    let said = failures(&n.children);
                    out.push(TestCase { id, seconds: n.seconds.unwrap_or(0.0), passed, said, cpu: 0.0 });
                }
                k if k.ends_with("test bundle") => walk(&n.children, &n.name, out),
                _ => walk(&n.children, bundle, out),
            }
        }
    }
    let report: Report = serde_json::from_str(text).context("xcresulttool's test results")?;
    walk(&report.nodes, "", out);
    Ok(())
}

/// A test is `<file>::<name>`, its file as moon names it (from the module's
/// root). A failure's message follows its line, and is no test: what a
/// failing test said is its line's end and the lines up to the next test's
/// or moon's total.
pub fn moon_tests(text: &str) -> impl Iterator<Item = (TestCase, u32)> + '_ {
    let mut out: Vec<(TestCase, u32)> = Vec::new();
    // What the last test read said, if it failed: its message goes on.
    let mut failing: Option<&mut String> = None;
    for line in text.lines() {
        if let Some(test) = moon_test(line) {
            out.push(test);
            failing = out.last_mut().filter(|(t, _)| !t.passed).map(|(t, _)| &mut t.said);
        } else if line.starts_with("Total tests: ") {
            failing = None;
        } else if let Some(said) = &mut failing {
            **said += "\n";
            **said += line;
        }
    }
    out.into_iter()
}

/// The test a line of `moon test -v` names, and the line it starts at.
fn moon_test(line: &str) -> Option<(TestCase, u32)> {
    let (_, rest) = line.strip_prefix('[')?.split_once("] test ")?;
    let (at, rest) = rest.split_once(" (\"")?;
    let (name, passed, said) = match (rest.rsplit_once("\") ok"), rest.rsplit_once("\") failed")) {
        (Some((n, "")), _) => (n, true, ""),
        (_, Some((n, said))) => (n, false, said.trim_start_matches(": ")),
        _ => return None,
    };
    let (file, line) = at.rsplit_once(':').unwrap_or((at, ""));
    let id = format!("{file}::{name}");
    Some((TestCase { id, seconds: 0.0, passed, said: said.into(), cpu: 0.0 }, line.parse().unwrap_or(0)))
}

#[cfg(test)]
mod t {
    use super::*;

    #[test]
    fn junit_reads_outcomes_and_skips() {
        let x = r#"<testsuites><testsuite name="s">
            <testcase classname="a" name="ok" time="0.5"/>
            <testcase classname="a" name="bad" time="1.25"><failure message="x">boom</failure></testcase>
            <testcase name="skip" time="0"><skipped/></testcase>
        </testsuite></testsuites>"#;
        let t = read(TestsFormat::Junit, &[x.into()]).unwrap();
        assert_eq!(
            t,
            vec![
                TestCase { id: "a::ok".into(), seconds: 0.5, passed: true, said: String::new(), cpu: 0.0 },
                TestCase { id: "a::bad".into(), seconds: 1.25, passed: false, said: "x\nboom".into(), cpu: 0.0 },
            ]
        );
    }

    /// Swift's reports hold a failure's message alone.
    #[test]
    fn junit_says_a_failures_message_and_the_output_captured() {
        let x = r#"<testsuite><testcase name="attr"><failure message="1 is not 2"/></testcase>
            <testcase name="printed"><failure>left: 2</failure><system-out>printed</system-out></testcase>
            <testcase name="error"><error>no way on</error><properties><property>p</property></properties><system-err>its own</system-err></testcase>
            <testcase name="fine"><system-out>printed</system-out></testcase></testsuite>"#;
        let t = read(TestsFormat::Junit, &[x.into()]).unwrap();
        let said: Vec<_> = t.iter().map(|t| t.said.as_str()).collect();
        assert_eq!(said, ["1 is not 2", "left: 2\nprinted", "no way on\nits own", ""]);
    }

    /// A failing test's words and its failing subtests', not a passing
    /// one's, another test's or the runner's.
    #[test]
    fn go_json_says_what_a_failing_test_and_its_subtests_said() {
        let j = r#"{"Action":"output","Package":"p","Test":"TestF","Output":"=== RUN   TestF\n"}
{"Action":"output","Package":"p","Test":"TestF","Output":"    a_test.go:3: logged\n"}
{"Action":"output","Package":"p","Test":"TestF/bad","Output":"    a_test.go:4: got 2, want 3\n"}
{"Action":"fail","Package":"p","Test":"TestF/bad","Elapsed":0}
{"Action":"output","Package":"p","Test":"TestF/good","Output":"    a_test.go:5: fine\n"}
{"Action":"pass","Package":"p","Test":"TestF/good","Elapsed":0}
{"Action":"output","Package":"p","Test":"TestF2","Output":"    a_test.go:9: another\n"}
{"Action":"output","Package":"q","Test":"TestF","Output":"    b_test.go:9: elsewhere\n"}
{"Action":"fail","Package":"p","Test":"TestF","Elapsed":0}"#;
        let t = read(TestsFormat::GoTestJson, &[j.into()]).unwrap();
        assert_eq!(t.len(), 1);
        assert_eq!(t[0].said, "    a_test.go:3: logged\n    a_test.go:4: got 2, want 3");
    }

    #[test]
    fn go_json_keeps_top_level_tests() {
        let j = r#"{"Action":"run","Package":"m/p","Test":"TestA"}
{"Action":"pass","Package":"m/p","Test":"TestA/sub","Elapsed":0.1}
{"Action":"pass","Package":"m/p","Test":"TestA","Elapsed":0.2}
{"Action":"fail","Package":"m/p","Test":"TestB","Elapsed":0}
{"Action":"pass","Package":"m/p","Elapsed":0.3}"#;
        let t = read(TestsFormat::GoTestJson, &[j.into()]).unwrap();
        assert_eq!(t.len(), 2);
        assert!(t[0].passed && t[0].id == "m/p::TestA" && t[0].seconds == 0.2);
        assert!(!t[1].passed);
    }

    #[test]
    fn moon_test_reads_each_line_and_skips_messages() {
        let o = "[m/calc] test calc/calc_test.mbt:2 (\"clamp low\") ok
[m/calc] test calc/calc_test.mbt:12 (\"fails\") failed: calc/calc_test.mbt:13:3-13:32@m/calc FAILED: `2 != 3`
diff:
-2 +3
[m/calc] test calc/calc.mbt:18 (\"says \\\\\\\"hi\\\\\\\") ok\") ok
Total tests: 3, passed: 2, failed: 1.";
        let t = read(TestsFormat::MoonTest, &[o.into()]).unwrap();
        let got: Vec<_> = t.iter().map(|t| (t.id.as_str(), t.passed, t.said.as_str())).collect();
        assert_eq!(
            got,
            [
                ("calc/calc_test.mbt::clamp low", true, ""),
                (
                    "calc/calc_test.mbt::fails",
                    false,
                    "calc/calc_test.mbt:13:3-13:32@m/calc FAILED: `2 != 3`\ndiff:\n-2 +3"
                ),
                (r#"calc/calc.mbt::says \\\"hi\\\") ok"#, true, "")
            ]
        );
    }
}
