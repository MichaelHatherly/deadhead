// Six unrelated helpers that share no file-local binding and never call one another,
// so the file splits into six independent concerns. Each has a distinct body shape.

public class CohesionOps {
    // deadhead-expect-file: low_cohesion
    public double celsiusToFahrenheit(double c) {
        return c * 9 / 5 + 32;
    }

    public bool isWeekend(int day) {
        return day == 6 || day == 7;
    }

    public string canonical(string text) {
        return toLower(trim(text));
    }

    public string label(int n) {
        if (n == 0) {
            return "zero";
        }
        return "other";
    }

    public int checksum(int[] xs, int n) {
        int total = 0;
        int i = 0;
        while (i < n) {
            total += xs[i];
            i = i + 1;
        }
        return total;
    }

    public int byteCount(string s) {
        return stringLength(s) + 1;
    }
}
