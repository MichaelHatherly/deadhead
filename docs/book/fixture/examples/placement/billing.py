def billing_load(key):
    return billing_parse(key) + billing_check(key)


def billing_parse(key):
    return billing_check(key) * 2


def billing_check(key):
    return len(key)
