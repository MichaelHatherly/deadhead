// Redundant-logic flags: a self comparison, an if whose arms are identical, and an
// empty body. Three units, under the cohesion floor.

class RedundantOps {
    static final int FLOOR = 0;

    boolean isValid(int x) {
        // deadhead-expect: identical_operands
        return x == x;
    }

    int pick(int flag, int a, int b) {
        // deadhead-expect: duplicate_branches
        if (flag > FLOOR) {
            return a + b;
        } else {
            return a + b;
        }
    }

    // deadhead-expect: empty_body
    void reset(int[] state) {
    }
}
