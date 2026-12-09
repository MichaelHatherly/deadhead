// Vocabulary twins: one ledger reconciler written straight through and again around a
// retry loop. They share no subtree, so the clone passes stay quiet, but their rare
// callee and identifier vocabulary pairs them as `:reimplementation`.

// deadhead-expect: reimplementation
fn reconcile_once(ledger: i64) -> i64 {
    let tally = ledger_tally(ledger);
    let drift = balance_drift(tally);
    let report = settle_ledger(ledger, tally + drift);
    audit_report(report);
    report
}

// deadhead-expect: reimplementation
fn reconcile_retrying(ledger: i64) -> Option<i64> {
    for _attempt in 0..3 {
        let tally = ledger_tally(ledger);
        let drift = balance_drift(tally);
        let report = settle_ledger(ledger, tally + drift);
        if audit_report(report) {
            return Some(report);
        }
    }
    None
}
