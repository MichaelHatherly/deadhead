// Redundant-logic flags: a self comparison, an if whose arms are identical, and an
// empty body. Three units, under the cohesion floor.

public struct RedundantOps {
    public static let floor = 0

    public func isValid(_ x: Int) -> Bool {
        // deadhead-expect: identical_operands
        return x == x
    }

    public func pick(_ flag: Int, _ a: Int, _ b: Int) -> Int {
        // deadhead-expect: duplicate_branches
        if flag > RedundantOps.floor {
            return a + b
        } else {
            return a + b
        }
    }

    // deadhead-expect: empty_body
    public func reset(_ state: [Int]) {
    }
}
