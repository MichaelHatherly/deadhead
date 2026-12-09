def shipping_cost(order):
    if order.country == "NZ":
        return domestic_shipping(order)
    return international_shipping(order)


def domestic_shipping(order):
    if order.total > 100:
        return 0
    return 15 if order.express else 5


def international_shipping(order):
    if not order.express:
        return 0 if order.total > 200 else 25
    if order.total <= 200:
        return 45
    return max((fragile_rate(item) for item in order.items), default=30)


def fragile_rate(item):
    if not item.fragile:
        return 30
    return 60 if item.weight > 10 else 40
