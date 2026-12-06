///|
test "adds" {
  assert_eq(@calc.add(2, 3), 5)
}

///|
test "adds again" {
  assert_eq(@calc.add(2, 3), 5)
}

///|
test "adult" {
  assert_true(@calc.is_adult(30))
}
