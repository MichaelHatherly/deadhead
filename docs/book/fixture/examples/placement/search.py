def search_load(key):
    return search_parse(key) + search_check(key)


def search_parse(key):
    return search_check(key) * 2


def search_check(key):
    return len(key)
