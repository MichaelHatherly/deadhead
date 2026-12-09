from domain.email import email_check, email_load, email_parse


def refresh_email(key):
    return email_load(key) + email_parse(key) + email_check(key)
