def order_total(items):
    return sum(item.price * item.quantity for item in items)


def apply_discount(total, code):
    if code == "TENOFF":
        return total * 0.9
    return total
