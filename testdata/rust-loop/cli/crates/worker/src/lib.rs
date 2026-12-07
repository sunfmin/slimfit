pub fn work(x: i64) -> i64 {
    m::twice(x)
}

#[cfg(test)]
mod tests {
    #[test]
    fn works() {
        assert_eq!(super::work(3), 8);
    }
}
