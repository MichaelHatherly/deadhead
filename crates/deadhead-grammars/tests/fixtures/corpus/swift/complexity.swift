// Scalar-metric smells, each planted well past its band. Three units, under the
// cohesion floor.

public struct ComplexityOps {
    public static let scale = 100

    // deadhead-expect: cyclomatic, cognitive_complexity, function_length, nesting_depth
    public func classify(_ grid: [Int], _ x: Int, _ y: Int, _ mode: Int) -> Int {
        var score = 0
        if x > 0 {
            if y > 0 {
                if mode == 1 {
                    if grid[0] > ComplexityOps.scale {
                        if grid[1] > ComplexityOps.scale {
                            if grid[2] > ComplexityOps.scale {
                                if grid[3] > ComplexityOps.scale {
                                    score += 8
                                } else {
                                    score += 7
                                }
                            } else {
                                score += 6
                            }
                        } else {
                            score += 5
                        }
                    } else if grid[0] < ComplexityOps.scale {
                        score += 4
                    } else {
                        score += 3
                    }
                } else if mode == 2 {
                    score += 2
                } else if mode == 3 {
                    score += 1
                } else {
                    score = 0
                }
            } else if y < 0 {
                if mode == 1 {
                    score -= 1
                } else if mode == 2 {
                    score -= 2
                } else {
                    score -= 3
                }
            } else {
                score = 0
            }
        } else if x < 0 {
            if y > 0 {
                if mode == 1 {
                    score -= 4
                } else if mode == 2 {
                    score -= 5
                } else if mode == 3 {
                    score -= 6
                } else {
                    score -= 7
                }
            } else if y < 0 {
                if mode == 1 {
                    score -= 8
                } else {
                    score -= 9
                }
            } else {
                score -= 10
            }
        } else {
            score += y
            score -= mode
        }
        for k in 0..<4 {
            if grid[k] > ComplexityOps.scale {
                score += 1
            } else if grid[k] < 0 {
                score -= 1
            }
        }
        while score > ComplexityOps.scale {
            score -= ComplexityOps.scale
        }
        while score < -ComplexityOps.scale {
            score += ComplexityOps.scale
        }
        return score
    }

    // deadhead-expect: parameter_count
    public func configure(_ a: Int, _ b: Int, _ c: Int, _ d: Int, _ e: Int, _ f: Int, _ g: Int, _ h: Int, _ i: Int) -> Int {
        return a + b + c + d + e + f + g + h + i + ComplexityOps.scale
    }

    // deadhead-expect: boolean_complexity
    public func eligible(_ a: Int, _ b: Int, _ c: Int, _ d: Int) -> Bool {
        return a > 0 && b > 0 && c > 0 && d > 0 && a < ComplexityOps.scale && b < ComplexityOps.scale && c < ComplexityOps.scale
    }
}
