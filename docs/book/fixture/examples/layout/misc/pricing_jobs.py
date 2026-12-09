from domain.pricing import pricing_check, pricing_load, pricing_parse


def refresh_pricing(key):
    return pricing_load(key) + pricing_parse(key) + pricing_check(key)
