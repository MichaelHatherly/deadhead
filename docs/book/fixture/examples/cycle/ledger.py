from customers import customers_step


def ledger_step(record):
    return customers_step(record) if record else None
