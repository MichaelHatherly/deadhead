// Redundant-logic flags: a self comparison, an if whose arms are identical, and an
// empty body. Three units, under the cohesion floor.

public class RedundantOps {
    public const int FLOOR = 0;

    public bool isValid(int x) {
        // deadhead-expect: identical_operands
        return x == x;
    }

    public int pick(int flag, int a, int b) {
        // deadhead-expect: duplicate_branches
        if (flag > FLOOR) {
            return a + b;
        } else {
            return a + b;
        }
    }

    // deadhead-expect: empty_body
    public void reset(int[] state) {
    }
}
