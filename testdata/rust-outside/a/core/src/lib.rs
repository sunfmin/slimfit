pub fn add(x: i64, y: i64) -> i64 {
    b::offset(x) + y
}

#[cfg(test)]
mod tests {
    #[test]
    fn adds() {
        assert_eq!(super::add(2, 3), 6);
    }
}
