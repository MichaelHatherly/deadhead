// Vocabulary twins: one ledger reconciler written straight through and again around a
// retry loop. They share no subtree, so the clone passes stay quiet, but their rare
// callee and identifier vocabulary pairs them as `:reimplementation`.

public class Reconciler {
    // deadhead-expect: reimplementation
    public int reconcileOnce(int ledger) {
        int tally = ledgerTally(ledger);
        int drift = balanceDrift(tally);
        int report = settleLedger(ledger, tally + drift);
        auditReport(report);
        return report;
    }

    // deadhead-expect: reimplementation
    public int reconcileRetrying(int ledger) {
        for (int attempt = 0; attempt < 3; attempt++) {
            int tally = ledgerTally(ledger);
            int drift = balanceDrift(tally);
            int report = settleLedger(ledger, tally + drift);
            if (auditReport(report)) {
                return report;
            }
        }
        return 0;
    }
}
