// Six unrelated helpers that share no file-local binding and never call one another,
// so the file splits into six independent concerns. Each has a distinct body shape.

// deadhead-expect-file: low_cohesion
pub fn celsiusToFahrenheit(c: f64) f64 {
    return c * 9.0 / 5.0 + 32.0;
}

pub fn isWeekend(day: u8) bool {
    return day == 6 or day == 7;
}

pub fn canonical(text: []const u8) []const u8 {
    return toLower(trim(text));
}

pub fn label(n: i32) []const u8 {
    if (n == 0) {
        return "zero";
    }
    return "other";
}

pub fn checksum(xs: []const i32, n: usize) i32 {
    var total: i32 = 0;
    var i: usize = 0;
    while (i < n) {
        total += xs[i];
        i = i + 1;
    }
    return total;
}

pub fn byteCount(s: []const u8) usize {
    return stringLength(s) + 1;
}
