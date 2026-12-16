// Cohesive: each method calls the next, so the file is one connected component.

public class CleanOps {
    public const double LO = 0.0;
    public const double HI = 1.0;

    public double clampv(double x, double lo, double hi) {
        if (x < lo) {
            return lo;
        }
        if (x > hi) {
            return hi;
        }
        return x;
    }

    public double normalize(double x) {
        return clampv(x, LO, HI);
    }

    public double scale(double x, double k) {
        return normalize(x) * k;
    }

    public double accumulate(double[] xs) {
        double total = 0.0;
        for (int i = 0; i < xs.Length; i++) {
            total += scale(xs[i], 2);
        }
        return total;
    }
}
