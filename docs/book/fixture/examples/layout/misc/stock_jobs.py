from domain.stock import stock_check, stock_load, stock_parse


def refresh_stock(key):
    return stock_load(key) + stock_parse(key) + stock_check(key)
