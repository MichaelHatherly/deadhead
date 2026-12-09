from ledger import ledger_step


def payments_step(record):
    return ledger_step(record) if record else None
