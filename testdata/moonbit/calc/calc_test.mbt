///|
test "adds" {
  assert_eq(@calc.add(2, 3), 5)
}

///|
test "adds again" {
  assert_eq(@calc.add(2, 3), 5)
}

///|
// Given a thirty year old applicant
// When the applicant checks eligibility
// Then the applicant qualifies as an adult
test "adult" {
  assert_true(@calc.is_adult(30))
}
