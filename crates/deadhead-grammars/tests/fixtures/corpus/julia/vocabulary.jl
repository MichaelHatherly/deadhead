# Vocabulary twins: one ledger reconciler written straight through and again around a
# retry loop. They share no subtree, so the clone passes stay quiet, but their rare
# callee and identifier vocabulary pairs them as `:reimplementation`.

# deadhead-expect: reimplementation
function reconcile_once(ledger)
    tally = ledger_tally(ledger)
    drift = balance_drift(tally)
    report = settle_ledger(ledger, tally + drift)
    audit_report(report)
    return report
end

# deadhead-expect: reimplementation
function reconcile_retrying(ledger)
    for attempt in 1:3
        tally = ledger_tally(ledger)
        drift = balance_drift(tally)
        report = settle_ledger(ledger, tally + drift)
        if audit_report(report)
            return report
        end
    end
    return nothing
end
