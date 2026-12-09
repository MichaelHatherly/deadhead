def audit_load(key):
    return audit_parse(key) + audit_check(key)


def audit_parse(key):
    return audit_check(key) * 2


def audit_check(key):
    return len(key)
