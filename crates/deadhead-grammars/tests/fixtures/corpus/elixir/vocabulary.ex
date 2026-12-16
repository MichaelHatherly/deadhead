# Vocabulary twins: one ledger reconciler written straight through and again around a retry
# loop. They share no subtree, so the clone passes stay quiet, but their rare callee and
# identifier vocabulary pairs them as `:reimplementation`.

defmodule Fixture.Vocabulary do
  # deadhead-expect: reimplementation
  def reconcile_once(ledger) do
    tally = ledger_tally(ledger)
    drift = balance_drift(tally)
    report = settle_ledger(ledger, tally + drift)
    audit_report(report)
    report
  end

  # deadhead-expect: reimplementation
  def reconcile_retrying(ledger) do
    Enum.find_value(1..3, fn _attempt ->
      tally = ledger_tally(ledger)
      drift = balance_drift(tally)
      report = settle_ledger(ledger, tally + drift)
      if audit_report(report), do: report
    end)
  end
end
