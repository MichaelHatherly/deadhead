def export_load(key):
    return export_parse(key) + export_check(key)


def export_parse(key):
    return export_check(key) * 2


def export_check(key):
    return len(key)
