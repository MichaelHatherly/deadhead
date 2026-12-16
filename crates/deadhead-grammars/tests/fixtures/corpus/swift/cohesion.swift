// Six unrelated helpers that share no file-local binding and never call one another,
// so the file splits into six independent concerns. Each has a distinct body shape.

public struct CohesionOps {
    // deadhead-expect-file: low_cohesion
    public func celsiusToFahrenheit(_ c: Double) -> Double {
        return c * 9 / 5 + 32
    }

    public func isWeekend(_ day: Int) -> Bool {
        return day == 6 || day == 7
    }

    public func canonical(_ text: String) -> String {
        return toLower(trim(text))
    }

    public func label(_ n: Int) -> String {
        if n == 0 {
            return "zero"
        }
        return "other"
    }

    public func checksum(_ xs: [Int], _ n: Int) -> Int {
        var total = 0
        var i = 0
        while i < n {
            total += xs[i]
            i = i + 1
        }
        return total
    }

    public func byteCount(_ s: String) -> Int {
        return stringLength(s) + 1
    }
}
