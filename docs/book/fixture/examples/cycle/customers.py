from orders import orders_step


def customers_step(record):
    return orders_step(record) if record else None
