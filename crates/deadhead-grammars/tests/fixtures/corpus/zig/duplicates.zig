// An exact clone pair: identical up to renamed identifiers, above the clone size
// floor.

// deadhead-expect: duplicate
pub fn totalPrice(items: []const f64, tax: f64) f64 {
    var subtotal: f64 = 0;
    var i: usize = 0;
    while (i < items.len) {
        subtotal = subtotal + items[i];
        i = i + 1;
    }
    const grand = subtotal + subtotal * tax;
    const rounded = roundValue(grand);
    return rounded;
}

// deadhead-expect: duplicate
pub fn finalAmount(rows: []const f64, rate: f64) f64 {
    var accum: f64 = 0;
    var i: usize = 0;
    while (i < rows.len) {
        accum = accum + rows[i];
        i = i + 1;
    }
    const whole = accum + accum * rate;
    const snapped = roundValue(whole);
    return snapped;
}
