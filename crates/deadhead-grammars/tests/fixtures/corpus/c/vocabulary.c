// Vocabulary twins: one ledger reconciler written straight through and again around a
// retry loop. They share no subtree, so the clone passes stay quiet, but their rare
// callee and identifier vocabulary pairs them as `:reimplementation`.

/* deadhead-expect: reimplementation */
int reconcile_once(int ledger) {
    int tally = ledger_tally(ledger);
    int drift = balance_drift(tally);
    int report = settle_ledger(ledger, tally + drift);
    audit_report(report);
    return report;
}

/* deadhead-expect: reimplementation */
int reconcile_retrying(int ledger) {
    for (int attempt = 0; attempt < 3; attempt++) {
        int tally = ledger_tally(ledger);
        int drift = balance_drift(tally);
        int report = settle_ledger(ledger, tally + drift);
        if (audit_report(report)) {
            return report;
        }
    }
    return 0;
}
