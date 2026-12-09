#!/usr/bin/env bash
# Vocabulary twins: one ledger reconciler written straight through and again around a
# retry loop. They share no subtree, so the clone passes stay quiet, but their rare
# callee and identifier vocabulary pairs them as `:reimplementation`.

# deadhead-expect: reimplementation
reconcile_once() {
  local tally drift report
  tally=$(ledger_tally "$1")
  drift=$(balance_drift "$tally")
  report=$(settle_ledger "$1" "$tally" "$drift")
  audit_report "$report"
  echo "$report"
}

# deadhead-expect: reimplementation
reconcile_retrying() {
  local tally drift report attempt
  for attempt in 1 2 3; do
    tally=$(ledger_tally "$1")
    drift=$(balance_drift "$tally")
    report=$(settle_ledger "$1" "$tally" "$drift")
    if audit_report "$report"; then
      echo "$report"
      return
    fi
  done
}
