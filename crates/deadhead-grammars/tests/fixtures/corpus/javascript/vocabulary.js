// Vocabulary twins: one ledger reconciler written straight through and again around a
// retry loop. They share no subtree, so the clone passes stay quiet, but their rare
// callee and identifier vocabulary pairs them as `:reimplementation`.

// deadhead-expect: reimplementation
function reconcileOnce(ledger) {
  const tally = ledgerTally(ledger);
  const drift = balanceDrift(tally);
  const report = settleLedger(ledger, tally + drift);
  auditReport(report);
  return report;
}

// deadhead-expect: reimplementation
function reconcileRetrying(ledger) {
  for (let attempt = 0; attempt < 3; attempt++) {
    const tally = ledgerTally(ledger);
    const drift = balanceDrift(tally);
    const report = settleLedger(ledger, tally + drift);
    if (auditReport(report)) {
      return report;
    }
  }
  return null;
}
