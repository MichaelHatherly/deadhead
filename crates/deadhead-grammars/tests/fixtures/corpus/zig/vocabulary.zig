// Vocabulary twins: one ledger reconciler written straight through and again around a
// retry loop. They share no subtree, so the clone passes stay quiet, but their rare
// callee and identifier vocabulary pairs them as `:reimplementation`.

// deadhead-expect: reimplementation
pub fn reconcileOnce(ledger: *Ledger) Report {
    const tally = ledgerTally(ledger);
    const drift = balanceDrift(tally);
    const report = settleLedger(ledger, tally + drift);
    auditReport(report);
    return report;
}

// deadhead-expect: reimplementation
pub fn reconcileRetrying(ledger: *Ledger) ?Report {
    var attempt: usize = 0;
    while (attempt < 3) : (attempt += 1) {
        const tally = ledgerTally(ledger);
        const drift = balanceDrift(tally);
        const report = settleLedger(ledger, tally + drift);
        if (auditReport(report)) {
            return report;
        }
    }
    return null;
}
