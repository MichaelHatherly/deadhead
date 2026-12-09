from invoices import invoices_step


def orders_step(record):
    return invoices_step(record) if record else None
