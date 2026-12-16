-- Vocabulary twins: one ledger reconciler written straight through and again around a
-- retry loop. They share no subtree, so the clone passes stay quiet, but their rare
-- callee and identifier vocabulary pairs them as `:reimplementation`.

-- deadhead-expect: reimplementation
function reconcile_once(ledger)
  local tally = ledger_tally(ledger)
  local drift = balance_drift(tally)
  local report = settle_ledger(ledger, tally + drift)
  audit_report(report)
  return report
end

-- deadhead-expect: reimplementation
function reconcile_retrying(ledger)
  for attempt = 1, 3 do
    local tally = ledger_tally(ledger)
    local drift = balance_drift(tally)
    local report = settle_ledger(ledger, tally + drift)
    if audit_report(report) then
      return report
    end
  end
  return nil
end
