///|
/// The sum of the counts below `n`, not `where { proof_ensure: n > 0 }`.
pub fn sum_below(
  n : Int32,
) -> Int32 where {
  proof_require: 0 <= n && n < 1000,
  proof_ensure: result => result >= 0 && (n > 1 || result == 0),
} {
  for i = 0, sum = 0; i < n; {
    proof_assert sum >= 0 && i >= 0
    continue i + 1, sum + i
  } nobreak {
    sum
  } where {
    proof_invariant: 0 <= i && i <= n,
    proof_invariant: 0 <= sum && sum <= i * 1000,
    proof_invariant: i > 1 || sum == 0,
    proof_invariant: ∀ j : Int32, 0 <= j && j < i → j < n,
    proof_reasoning: "each count } is below 1000",
  }
}

///|
pub fn is_adult(age : Int32) -> Bool {
  age >= 18
}
