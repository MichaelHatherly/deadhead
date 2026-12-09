from core.money import add_tax, format_price, from_cents, to_cents


def checkout(total):
    total = add_tax(from_cents(to_cents(total)), 0.1)
    total = add_tax(from_cents(to_cents(total)), 0.2)
    total = add_tax(from_cents(to_cents(total)), 0.3)
    total = add_tax(from_cents(to_cents(total)), 0.4)
    return format_price(total)


def refund(total):
    return format_price(from_cents(to_cents(total)))
