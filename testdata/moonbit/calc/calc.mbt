///|
pub fn add(a : Int32, b : Int32) -> Int32 {
  a + b
}

///|
pub fn unused(x : Int32) -> Int32 {
  if x > 10 {
    x * 2
  } else {
    x + 7
  }
}

///|
pub fn is_adult(age : Int32) -> Bool {
  age >= 18
}

///|
test "adds inline" {
  assert_eq(add(2, 3), 5)
}
