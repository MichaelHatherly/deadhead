// Cohesive: each method calls the next, so the file is one connected component.

public struct CleanOps {
    public static let lo = 0.0
    public static let hi = 1.0

    public func clampv(_ x: Double, _ lo: Double, _ hi: Double) -> Double {
        if x < lo {
            return lo
        }
        if x > hi {
            return hi
        }
        return x
    }

    public func normalize(_ x: Double) -> Double {
        return clampv(x, CleanOps.lo, CleanOps.hi)
    }

    public func scale(_ x: Double, _ k: Double) -> Double {
        return normalize(x) * k
    }

    public func accumulate(_ xs: [Double]) -> Double {
        var total = 0.0
        for i in 0..<xs.count {
            total += scale(xs[i], 2)
        }
        return total
    }
}
