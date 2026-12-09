def pricing_load(key):
    return pricing_parse(key) + pricing_check(key)


def pricing_parse(key):
    return pricing_check(key) * 2


def pricing_check(key):
    return len(key)
