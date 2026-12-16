// Cohesive: each function calls the next, so the file is one connected component.

const lo: f64 = 0.0;
const hi: f64 = 1.0;

fn clampv(x: f64, low: f64, high: f64) f64 {
    if (x < low) {
        return low;
    }
    if (x > high) {
        return high;
    }
    return x;
}

fn normalize(x: f64) f64 {
    return clampv(x, lo, hi);
}

fn scale(x: f64, k: f64) f64 {
    return normalize(x) * k;
}

pub fn accumulate(xs: []const f64) f64 {
    var total: f64 = 0.0;
    for (xs) |x| {
        total += scale(x, 2.0);
    }
    return total;
}
