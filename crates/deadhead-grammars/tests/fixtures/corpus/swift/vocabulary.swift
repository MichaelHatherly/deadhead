// Vocabulary twins: one ledger reconciler written straight through and again around a
// retry loop. They share no subtree, so the clone passes stay quiet, but their rare
// callee and identifier vocabulary pairs them as `:reimplementation`.

public struct Reconciler {
    // deadhead-expect: reimplementation
    public func reconcileOnce(_ ledger: Int) -> Int {
        let tally = ledgerTally(ledger)
        let drift = balanceDrift(tally)
        let report = settleLedger(ledger, tally + drift)
        auditReport(report)
        return report
    }

    // deadhead-expect: reimplementation
    public func reconcileRetrying(_ ledger: Int) -> Int {
        for _ in 0..<3 {
            let tally = ledgerTally(ledger)
            let drift = balanceDrift(tally)
            let report = settleLedger(ledger, tally + drift)
            if auditReport(report) {
                return report
            }
        }
        return 0
    }
}
