// Scalar-metric smells, each planted well past its band. Three units, under the
// cohesion floor.

const scale = 100;

// deadhead-expect: cyclomatic, cognitive_complexity, function_length, nesting_depth
pub fn classify(grid: []const i32, x: i32, y: i32, mode: i32) i32 {
    var score: i32 = 0;
    if (x > 0) {
        if (y > 0) {
            if (mode == 1) {
                if (grid[0] > scale) {
                    if (grid[1] > scale) {
                        if (grid[2] > scale) {
                            if (grid[3] > scale) {
                                score = score + 8;
                            } else {
                                score = score + 7;
                            }
                        } else {
                            score = score + 6;
                        }
                    } else {
                        score = score + 5;
                    }
                } else if (grid[0] < scale) {
                    score = score + 4;
                } else {
                    score = score + 3;
                }
            } else if (mode == 2) {
                score = score + 2;
            } else if (mode == 3) {
                score = score + 1;
            } else {
                score = 0;
            }
        } else if (y < 0) {
            if (mode == 1) {
                score = score - 1;
            } else if (mode == 2) {
                score = score - 2;
            } else {
                score = score - 3;
            }
        } else {
            score = 0;
        }
    } else if (x < 0) {
        if (y > 0) {
            if (mode == 1) {
                score = score - 4;
            } else if (mode == 2) {
                score = score - 5;
            } else if (mode == 3) {
                score = score - 6;
            } else {
                score = score - 7;
            }
        } else if (y < 0) {
            if (mode == 1) {
                score = score - 8;
            } else {
                score = score - 9;
            }
        } else {
            score = score - 10;
        }
    } else {
        score = score + y;
        score = score - mode;
    }
    var k: usize = 0;
    while (k < grid.len) : (k += 1) {
        if (grid[k] > scale) {
            score = score + 1;
        } else if (grid[k] < 0) {
            score = score - 1;
        }
    }
    while (score > scale) {
        score = score - scale;
    }
    while (score < -scale) {
        score = score + scale;
    }
    return score;
}

// deadhead-expect: parameter_count
pub fn configure(a: i32, b: i32, c: i32, d: i32, e: i32, f: i32, g: i32, h: i32, i: i32) i32 {
    return a + b + c + d + e + f + g + h + i + scale;
}

// deadhead-expect: boolean_complexity
pub fn eligible(a: i32, b: i32, c: i32, d: i32) bool {
    return a > 0 and b > 0 and c > 0 and d > 0 and a < scale and b < scale and c < scale;
}
