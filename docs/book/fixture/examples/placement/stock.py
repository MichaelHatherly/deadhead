def stock_load(key):
    return stock_parse(key) + stock_check(key)


def stock_parse(key):
    return stock_check(key) * 2


def stock_check(key):
    return len(key)
