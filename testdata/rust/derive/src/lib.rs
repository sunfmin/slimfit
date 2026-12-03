use proc_macro::TokenStream;

/// Expands to `2`.
#[proc_macro]
pub fn two(_input: TokenStream) -> TokenStream {
    twice(1).to_string().parse().unwrap()
}

fn twice(x: u32) -> u32 {
    x * 2
}

#[cfg(test)]
mod tests {
    #[test]
    fn doubles() {
        assert_eq!(super::twice(2), 4);
    }
}
