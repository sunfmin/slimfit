//! MoonBit source, read as slimfit needs it: test blocks, calls and proof
//! clauses. The
//! one place that reads MoonBit syntax; the others ask it.
//!
//! `moon fmt` writes every top-level item from column 0 and closes it with a
//! `}` alone at column 0, so a block is read by its lines, not its braces:
//! braces in strings and `#|` multi-line strings never count.

use std::ops::Range;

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

/// `body` with only its code left, each character of it in its place: a
/// comment is cut off, and what a string holds is blank.
pub fn code(body: &str) -> String {
    let mut code = String::new();
    for line in body.lines() {
        if line.trim_start().starts_with("#|") || line.trim_start().starts_with("$|") {
            code.push('\n');
            continue;
        }
        let mut chars = line.chars().peekable();
        while let Some(c) = chars.next() {
            match c {
                '/' if chars.peek() == Some(&'/') => break,
                '"' | '\'' => {
                    code.push(c);
                    while let Some(q) = chars.next() {
                        if q == c {
                            code.push(c);
                            break;
                        }
                        code.push(' ');
                        if q == '\\' && chars.next().is_some() {
                            code.push(' ');
                        }
                    }
                }
                _ => code.push(c),
            }
        }
        code.push('\n');
    }
    code
}

/// Where `text` holds what only `moon prove` reads, and the compiler drops:
/// a `where { … }` (a function's contract, a loop's invariants), and a
/// `proof_assert` or `proof_let` statement. Each from its first character up
/// to its end, as (line, column), 1-based and in characters. One whose end
/// is not found is none.
pub fn proofs(text: &str) -> Vec<Range<(u32, u32)>> {
    let code = code(text);
    let at: Vec<((u32, u32), char)> = (code.split_inclusive('\n').zip(1..))
        .flat_map(|(line, l)| line.chars().zip(1..).map(move |(c, column)| ((l, column), c)))
        .collect();
    let word = |c: char| c.is_alphanumeric() || c == '_';
    let (mut out, mut i) = (Vec::new(), 0);
    while i < at.len() {
        let name: String = at[i..].iter().map(|(_, c)| *c).take_while(|c| word(*c)).collect();
        let after = i + name.chars().count();
        let end = match name.as_str() {
            "where" => proof_end(&at[after..], true),
            "proof_assert" | "proof_let" => proof_end(&at[after..], false),
            _ => None,
        };
        if let Some(end) = end {
            out.push(at[i].0..at[after + end].0);
        }
        i = end.map_or(after.max(i + 1), |end| after + end);
    }
    out
}

/// Where in `code`, what follows its first word, a proof clause ends: a
/// `block` at the `}` that closes it; a statement at the `;`, the line's end
/// or the bracket around it that ends its expression, which a line that ends
/// in an operator or a comma does not.
fn proof_end(code: &[((u32, u32), char)], block: bool) -> Option<usize> {
    let (mut depth, mut last) = (0, ' ');
    for (i, &(_, c)) in code.iter().enumerate() {
        match c {
            '{' | '(' | '[' => depth += 1,
            '}' | ')' | ']' => {
                depth -= 1;
                if depth < 0 || block && depth == 0 {
                    return Some(i);
                }
            }
            '\n' | ';' if !block && depth == 0 && (last.is_alphanumeric() || "_)]}\"'".contains(last)) => {
                return Some(i);
            }
            _ if block && depth == 0 && !c.is_whitespace() => return None,
            _ => {}
        }
        if !c.is_whitespace() {
            last = c;
        }
    }
    None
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

    /// The text of each proof clause: of a contract, its columns counted in
    /// characters whatever it holds, never the body after it; none of a
    /// comment, a string or a name that only holds a clause's word.
    #[test]
    fn proof_clauses_end_where_the_code_goes_on() {
        let text = r##"/// where { proof_ensure: a > 0 }
fn f(n : Int) -> Bool where { proof_ensure: r => (∀ j : Int, j > n → j > 0) || r } { n > 1 }
fn g(nowhere : Int, where_ : Int) -> Int {
  let s = "where { \" proof_assert 1 > 0"
  let t =
    #|where {
  proof_assert n > 0 &&
    (n
    > 1)
  proof_let k = n + 1; h(n > 2)
  if a { proof_assert n > 3 } else { n > 4 }
  for i = 0; i < n; {
  } where {
    proof_reasoning: "a } b", // }
    proof_invariant: (match i { 0 => true; _ => i > 0 }),
  }
  n > 5
}
fn open() -> Int where {"##;
        let lines: Vec<Vec<char>> = text.lines().map(|l| l.chars().collect()).collect();
        let read = |p: Range<(u32, u32)>| -> String {
            (p.start.0..=p.end.0)
                .map(|l| {
                    let line = &lines[l as usize - 1];
                    let from = if l == p.start.0 { p.start.1 as usize - 1 } else { 0 };
                    let to = if l == p.end.0 { p.end.1 as usize - 1 } else { line.len() };
                    line[from..to].iter().collect::<String>()
                })
                .collect::<Vec<_>>()
                .join("\n")
        };
        assert_eq!(
            proofs(text).into_iter().map(read).collect::<Vec<_>>(),
            [
                "where { proof_ensure: r => (∀ j : Int, j > n → j > 0) || r ",
                "proof_assert n > 0 &&\n    (n\n    > 1)",
                "proof_let k = n + 1",
                "proof_assert n > 3 ",
                "where {\n    proof_reasoning: \"a } b\", // }\n    \
                 proof_invariant: (match i { 0 => true; _ => i > 0 }),\n  ",
            ]
        );
    }

    #[test]
    fn test_blocks_run_to_their_closing_brace_at_column_0() {
        let text = "///|\npub fn f() -> Int {\n  1\n}\n\n///|\ntest \"f\" {\n  let s = \"}\"\n  if true {\n  }\n}\n\
                    \n///|\ntest { }\nasync test \"g\" {\n  ()\n}\n///|\nfn testing() -> Unit {\n}\ntest \"open\" {\n  ()\n";
        assert_eq!(test_blocks(text), vec![(7, 11), (14, 14), (15, 17), (21, 22)]);
    }
}
