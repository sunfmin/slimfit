pub fn base(x: i64) -> i64 {
    x + 1
}

/// Data outside cli/, read by `../`.
pub const NAME: &str = include_str!("../../../../domain/name.txt");
