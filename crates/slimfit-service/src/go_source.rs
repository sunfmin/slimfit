//! Go source, read as slimfit needs it: where a top-level test function is,
//! and its text. gofmt, which Go code is written through, ends a top-level
//! `func` with a `}` alone at the start of a line (or on its own line, when
//! the whole func is one line): one rule, no parsing.

/// Where top-level test `name` of package `package` (an import path, as
/// `go test -json` names it) is: the `func <name>(` line of the one test
/// file in `files` whose directory is that package, by the `module` of the
/// nearest `go.mod` above it (`read` gives a repository path's text). The
/// module's root package is its `go.mod`'s own directory.
pub fn test_function<'a>(
    files: impl IntoIterator<Item = &'a String>,
    read: impl Fn(&str) -> Option<String>,
    package: &str,
    name: &str,
) -> Option<(String, u32)> {
    let head = format!("func {name}(");
    let mut found = files.into_iter().filter(|f| f.ends_with("_test.go")).filter_map(|f| {
        let dir = f.rsplit_once('/').map_or("", |(d, _)| d);
        // A cheap test before go.mod is read: the package's path ends with its directory.
        (dir.is_empty() || package == dir || package.ends_with(&format!("/{dir}"))).then_some(())?;
        (package_of(dir, &read)? == package).then_some(())?;
        let line = read(f)?.lines().position(|l| l.starts_with(&head))?;
        Some((f.clone(), line as u32 + 1))
    });
    let first = found.next()?;
    found.next().is_none().then_some(first)
}

/// The import path of the package in repository directory `dir` (`""` is
/// the repository's root): the `module` of the nearest `go.mod` at or above
/// it, joined with the rest of `dir` below that.
fn package_of(dir: &str, read: impl Fn(&str) -> Option<String>) -> Option<String> {
    let mut at = dir;
    loop {
        let go_mod = if at.is_empty() { "go.mod".to_string() } else { format!("{at}/go.mod") };
        let module = read(&go_mod).and_then(|t| {
            t.lines().find_map(|l| Some(l.trim().strip_prefix("module")?.trim().trim_matches('"').to_string()))
        });
        if let Some(module) = module.filter(|m| !m.is_empty()) {
            let below = dir[at.len()..].trim_start_matches('/');
            return Some(if below.is_empty() { module } else { format!("{module}/{below}") });
        }
        if at.is_empty() {
            return None;
        }
        at = at.rsplit_once('/').map_or("", |(d, _)| d);
    }
}

/// The text of the top-level func whose first line is `line` (1-based) of
/// `text`: to its closing `}`. `None` when there is no such line or the
/// func does not end.
pub fn func_text(text: &str, line: u32) -> Option<String> {
    let lines: Vec<&str> = text.lines().collect();
    let start = line.checked_sub(1)? as usize;
    let first = lines.get(start)?;
    let end = if first.trim_end().ends_with('}') {
        start
    } else {
        start + 1 + lines[start + 1..].iter().position(|l| l.starts_with('}'))?
    };
    Some(lines[start..=end].join("\n"))
}

/// A simple function declaration on one line.
pub fn fn_name(line: &str) -> Option<&str> {
    let (name, _) = line.strip_prefix("func ")?.split_once('(')?;
    (!name.is_empty()).then_some(name)
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A test is found in its package's test file only, its package's
    /// directory read from the nearest go.mod (the module's root package
    /// among them, though another package's file has the same name; and
    /// not another package's test of the same name, in a file of a name
    /// no other has), and its text runs to the `}` that ends it, not to one inside it.
    #[test]
    fn finds_a_test_and_its_text() {
        let text = "package p\n\nfunc TestA(t *testing.T) {\n\tif x {\n\t}\n}\n\nfunc TestB(t *testing.T) {}\n";
        let files = [
            "internal/p/a_test.go",
            "p/a_test.go",
            "q/a_test.go",
            "q/b_test.go",
            "p/a.go",
            "a_test.go",
            "svc/a_test.go",
            "lib/a_test.go",
        ]
        .map(String::from);
        let read = |f: &str| match f {
            "go.mod" => Some("module m\n\ngo 1.22\n".to_string()),
            "svc/go.mod" => Some("module \"x.org/svc\"\n".to_string()),
            "lib/go.mod" => Some("module lib\n".to_string()),
            f if f.ends_with("go.mod") => None,
            _ => Some(text.to_string()),
        };
        assert_eq!(test_function(&files, read, "m/p", "TestA"), Some(("p/a_test.go".into(), 3)));
        assert_eq!(test_function(&files, read, "m", "TestA"), Some(("a_test.go".into(), 3)));
        assert_eq!(test_function(&files, read, "x.org/svc", "TestA"), Some(("svc/a_test.go".into(), 3)));
        assert_eq!(test_function(&files, read, "lib", "TestA"), Some(("lib/a_test.go".into(), 3)));
        assert_eq!(test_function(&files, read, "m/p", "TestC"), None);
        let no_module = |f: &str| (!f.ends_with("go.mod")).then(|| text.to_string());
        assert_eq!(test_function(&files, no_module, "m", "TestA"), None);
        assert_eq!(func_text(text, 3).unwrap(), "func TestA(t *testing.T) {\n\tif x {\n\t}\n}");
        assert_eq!(func_text(text, 8).unwrap(), "func TestB(t *testing.T) {}");
        assert_eq!(func_text("func TestA() {\n", 1), None);
    }
}
