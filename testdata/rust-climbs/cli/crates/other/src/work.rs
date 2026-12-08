pub fn twice(x: i64) -> i64 {
    x * 2
}

#[cfg(test)]
mod tests {
    #[test]
    fn doubles() {
        assert_eq!(super::twice(3), 6);
    }
}
