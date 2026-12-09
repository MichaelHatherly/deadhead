<?php

// Redundant-logic flags: a self comparison, an if whose arms are identical, and an
// empty body. Three units, under the cohesion floor.

const FLOOR = 0;

function is_valid($x) {
    // deadhead-expect: identical_operands
    return $x == $x;
}

function pick($flag, $a, $b) {
    // deadhead-expect: duplicate_branches
    if ($flag > FLOOR) {
        return $a + $b;
    } else {
        return $a + $b;
    }
}

// deadhead-expect: empty_body
function reset($state) {
}
