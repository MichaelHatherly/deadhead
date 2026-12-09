package corpus

// Vocabulary twins: one ledger reconciler written straight through and again around a
// retry loop. They share no subtree, so the clone passes stay quiet, but their rare
// callee and identifier vocabulary pairs them as `:reimplementation`.

// deadhead-expect: reimplementation
func reconcileOnce(ledger int) int {
	tally := ledgerTally(ledger)
	drift := balanceDrift(tally)
	report := settleLedger(ledger, tally+drift)
	auditReport(report)
	return report
}

// deadhead-expect: reimplementation
func reconcileRetrying(ledger int) int {
	for attempt := 0; attempt < 3; attempt++ {
		tally := ledgerTally(ledger)
		drift := balanceDrift(tally)
		report := settleLedger(ledger, tally+drift)
		if auditReport(report) {
			return report
		}
	}
	return 0
}
