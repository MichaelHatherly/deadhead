from app.settings import currency


def to_cents(amount):
    return int(round(amount * 100))


def from_cents(cents):
    return cents / 100


def add_tax(amount, rate):
    return amount + amount * rate


def format_price(amount):
    return f"{from_cents(to_cents(amount)):.2f} {currency()}"
