// An exact clone pair: identical up to renamed identifiers, above the clone size
// floor.

public struct DuplicateOps {
    // deadhead-expect: duplicate
    public func totalPrice(_ items: [Int], _ tax: Int) -> Int {
        var subtotal = 0
        for i in 0..<items.count {
            subtotal = subtotal + items[i]
        }
        let grand = subtotal + subtotal * tax
        let rounded = roundValue(grand)
        return rounded
    }

    // deadhead-expect: duplicate
    public func finalAmount(_ rows: [Int], _ rate: Int) -> Int {
        var accum = 0
        for i in 0..<rows.count {
            accum = accum + rows[i]
        }
        let whole = accum + accum * rate
        let snapped = roundValue(whole)
        return snapped
    }
}
