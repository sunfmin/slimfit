//! MoonBit source, read as slimfit needs it: its inline `test` blocks. The
//! one place that reads MoonBit syntax; the others ask it.
//!
//! `moon fmt` writes every top-level item from column 0 and closes it with a
//! `}` alone at column 0, so a block is read by its lines, not its braces:
//! braces in strings and `#|` multi-line strings never count.

/// Line ranges (1-based, inclusive) of top-level `test` blocks (`test "name"
/// { … }`, `test { … }`, `async test …`): from the `test` line to the `}`
/// that closes it at column 0, or the last line.
pub fn test_blocks(text: &str) -> Vec<(u32, u32)> {
    let lines: Vec<&str> = text.lines().collect();
    let mut out = Vec::new();
    let mut i = 0;
    while i < lines.len() {
        let l = lines[i].strip_prefix("async ").unwrap_or(lines[i]);
        if !(l.starts_with("test ") || l.starts_with("test{")) {
            i += 1;
            continue;
        }
        let end = if l.trim_end().ends_with('}') {
            i
        } else {
            (i + 1..lines.len()).find(|&j| lines[j].trim_end() == "}").unwrap_or(lines.len() - 1)
        };
        out.push((i as u32 + 1, end as u32 + 1));
        i = end + 1;
    }
    out
}

#[cfg(test)]
mod t {
    use super::*;

    #[test]
    fn test_blocks_run_to_their_closing_brace_at_column_0() {
        let text = "///|\npub fn f() -> Int {\n  1\n}\n\n///|\ntest \"f\" {\n  let s = \"}\"\n  if true {\n  }\n}\n\
                    \n///|\ntest { }\nasync test \"g\" {\n  ()\n}\n///|\nfn testing() -> Unit {\n}\ntest \"open\" {\n  ()\n";
        assert_eq!(test_blocks(text), vec![(7, 11), (14, 14), (15, 17), (21, 22)]);
    }
}
