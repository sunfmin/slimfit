//! MoonBit source, read as slimfit needs it: test blocks and calls. The
//! one place that reads MoonBit syntax; the others ask it.
//!
//! `moon fmt` writes every top-level item from column 0 and closes it with a
//! `}` alone at column 0, so a block is read by its lines, not its braces:
//! braces in strings and `#|` multi-line strings never count.

pub fn is_test(line: &str) -> bool {
    let l = line.strip_prefix("async ").unwrap_or(line);
    l.starts_with("test ") || l.starts_with("test{")
}

fn end(lines: &[&str], i: usize) -> Option<usize> {
    if lines[i].trim_end().ends_with('}') {
        Some(i)
    } else {
        (i + 1..lines.len()).find(|&j| lines[j].trim_end() == "}")
    }
}

/// Line ranges (1-based, inclusive) of top-level `test` blocks (`test "name"
/// { … }`, `test { … }`, `async test …`): from the `test` line to the `}`
/// that closes it at column 0, or the last line.
pub fn test_blocks(text: &str) -> Vec<(u32, u32)> {
    let lines: Vec<&str> = text.lines().collect();
    let mut out = Vec::new();
    let mut i = 0;
    while i < lines.len() {
        if !is_test(lines[i]) {
            i += 1;
            continue;
        }
        let end = end(&lines, i).unwrap_or(lines.len() - 1);
        out.push((i as u32 + 1, end as u32 + 1));
        i = end + 1;
    }
    out
}

pub fn item_text(text: &str, line: u32) -> Option<String> {
    let lines: Vec<_> = text.lines().collect();
    let i = line.checked_sub(1)? as usize;
    let first = *lines.get(i)?;
    if !is_test(first) && fn_name(first).is_none() {
        return None;
    }
    Some(lines[i..=end(&lines, i)?].join("\n"))
}

/// The name in the head of a top-level function, or of an impl's method
/// (`impl T for U with fn m(`).
pub fn fn_name(line: &str) -> Option<&str> {
    let line = line.strip_prefix("pub ").unwrap_or(line);
    let method = line.strip_prefix("impl").and_then(|l| l.split_once(" with ")).map(|(_, method)| method);
    let line = method.unwrap_or(line);
    let rest = line.strip_prefix("async ").unwrap_or(line).strip_prefix("fn")?;
    let rest = if rest.starts_with('[') { rest.split_once(']')?.1 } else { rest };
    let name = rest.strip_prefix(' ')?.split_once('(')?.0.trim();
    (!name.is_empty() && name.chars().all(|c| c.is_alphanumeric() || c == '_' || c == ':')).then_some(name)
}

/// Leave only code in which a call can occur, including in a one-line test.
pub fn code(body: &str) -> String {
    let mut code = String::new();
    for line in body.lines() {
        if line.trim_start().starts_with("#|") || line.trim_start().starts_with("$|") {
            continue;
        }
        let mut chars = line.chars().peekable();
        while let Some(c) = chars.next() {
            match c {
                '/' if chars.peek() == Some(&'/') => break,
                '"' | '\'' => {
                    while let Some(q) = chars.next() {
                        if q == c {
                            break;
                        }
                        if q == '\\' {
                            chars.next();
                        }
                    }
                    code.push(' ');
                }
                _ => code.push(c),
            }
        }
        code.push('\n');
    }
    code
}

/// A bare call must be local. For @package.function require the package's
/// directory name. An alias we cannot resolve costs a missed candidate.
pub fn call(body: &str, test: &str, file: &str, name: &str) -> Option<usize> {
    let package = std::path::Path::new(file).parent()?;
    let local = std::path::Path::new(test).parent()? == package;
    body.match_indices(&format!("{name}(")).find_map(|(at, _)| {
        let before = &body[..at];
        if let Some(prefix) = before.strip_suffix('.') {
            let (_, qualifier) = prefix.rsplit_once('@')?;
            return (package.file_name()? == qualifier).then_some(at);
        }
        (local && !before.ends_with(|c: char| c.is_alphanumeric() || matches!(c, '_' | ':' | '@'))).then_some(at)
    })
}

#[cfg(test)]
mod t {
    use super::*;

    #[test]
    fn only_direct_calls_inside_the_test_name_a_covered_function() {
        let text = r##"async test "total()" {
  // total()
  let s = "total()"
  let t =
    #|total()
  @other.total()
  subtotal()
  let price = 7 / @cart.checkout()
}
test "another" { total() }"##;
        let body = code(&item_text(text, 1).unwrap());
        let call_at = |file, name| call(&body, "cart/cart_test.mbt", file, name);
        assert_eq!(call_at("cart/cart.mbt", "total"), None);
        assert_eq!(call_at("other/shop.mbt", "checkout"), None);
        assert!(call_at("cart/cart.mbt", "checkout").is_some());
        let body = code(&item_text(text, 10).unwrap());
        assert!(call(&body, "cart/test.mbt", "cart/cart.mbt", "total").is_some());
        assert_eq!(call(&body, "cart/test.mbt", "other/cart.mbt", "total"), None);
        assert_eq!(fn_name("pub async fn checkout() -> Int {"), Some("checkout"));
    }

    #[test]
    fn test_blocks_run_to_their_closing_brace_at_column_0() {
        let text = "///|\npub fn f() -> Int {\n  1\n}\n\n///|\ntest \"f\" {\n  let s = \"}\"\n  if true {\n  }\n}\n\
                    \n///|\ntest { }\nasync test \"g\" {\n  ()\n}\n///|\nfn testing() -> Unit {\n}\ntest \"open\" {\n  ()\n";
        assert_eq!(test_blocks(text), vec![(7, 11), (14, 14), (15, 17), (21, 22)]);
    }
}
