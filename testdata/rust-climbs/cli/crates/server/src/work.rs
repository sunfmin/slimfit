pub fn add(x: i64, y: i64) -> i64 {
    x + y
}

pub fn late(age: i64) -> bool {
    age > 7
}

#[cfg(test)]
mod tests {
    #[test]
    fn adds() {
        assert_eq!(super::add(2, 3), 5);
    }

    #[test]
    fn is_late() {
        assert!(super::late(9));
    }
}
