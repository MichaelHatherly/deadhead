// Scalar-metric smells, each planted well past its band. Three units, under the
// cohesion floor.

public class ComplexityOps {
    public const int SCALE = 100;

    // deadhead-expect: cyclomatic, cognitive_complexity, function_length, nesting_depth
    public int classify(int[] grid, int x, int y, int mode) {
        int score = 0;
        if (x > 0) {
            if (y > 0) {
                if (mode == 1) {
                    if (grid[0] > SCALE) {
                        if (grid[1] > SCALE) {
                            if (grid[2] > SCALE) {
                                if (grid[3] > SCALE) {
                                    score += 8;
                                } else {
                                    score += 7;
                                }
                            } else {
                                score += 6;
                            }
                        } else {
                            score += 5;
                        }
                    } else if (grid[0] < SCALE) {
                        score += 4;
                    } else {
                        score += 3;
                    }
                } else if (mode == 2) {
                    score += 2;
                } else if (mode == 3) {
                    score += 1;
                } else {
                    score = 0;
                }
            } else if (y < 0) {
                if (mode == 1) {
                    score -= 1;
                } else if (mode == 2) {
                    score -= 2;
                } else {
                    score -= 3;
                }
            } else {
                score = 0;
            }
        } else if (x < 0) {
            if (y > 0) {
                if (mode == 1) {
                    score -= 4;
                } else if (mode == 2) {
                    score -= 5;
                } else if (mode == 3) {
                    score -= 6;
                } else {
                    score -= 7;
                }
            } else if (y < 0) {
                if (mode == 1) {
                    score -= 8;
                } else {
                    score -= 9;
                }
            } else {
                score -= 10;
            }
        } else {
            score += y;
            score -= mode;
        }
        for (int k = 0; k < 4; k++) {
            if (grid[k] > SCALE) {
                score += 1;
            } else if (grid[k] < 0) {
                score -= 1;
            }
        }
        while (score > SCALE) {
            score -= SCALE;
        }
        while (score < -SCALE) {
            score += SCALE;
        }
        return score;
    }

    // deadhead-expect: parameter_count
    public int configure(int a, int b, int c, int d, int e, int f, int g, int h, int i) {
        return a + b + c + d + e + f + g + h + i + SCALE;
    }

    // deadhead-expect: boolean_complexity
    public bool eligible(int a, int b, int c, int d) {
        return a > 0 && b > 0 && c > 0 && d > 0 && a < SCALE && b < SCALE && c < SCALE;
    }
}
