def email_load(key):
    return email_parse(key) + email_check(key)


def email_parse(key):
    return email_check(key) * 2


def email_check(key):
    return len(key)
