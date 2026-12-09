from payments import payments_step


def invoices_step(record):
    return payments_step(record) if record else None
