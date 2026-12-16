// `combine` uses only home's functions and none of its own file's, so its whole
// coupling lands in home: feature envy. It belongs in home.zig, where its neighbourhood
// lives.
const home = @import("home.zig");

// deadhead-expect: misplaced
pub fn combine(x: i32) i32 {
    return home.base(x) + home.scale(x) + home.shift(x);
}
