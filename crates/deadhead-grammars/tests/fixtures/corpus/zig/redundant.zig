// Redundant-logic flags: a self comparison, an if whose arms are identical, and an
// empty body. Three units, under the cohesion floor.

const floor = 0;

pub fn isValid(x: i32) bool {
    // deadhead-expect: identical_operands
    return x == x;
}

pub fn pick(flag: i32, a: i32, b: i32) i32 {
    // deadhead-expect: duplicate_branches
    if (flag > floor) {
        return a + b;
    } else {
        return a + b;
    }
}

// deadhead-expect: empty_body
pub fn reset(state: *i32) void {
}
