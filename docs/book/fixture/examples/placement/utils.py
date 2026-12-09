from pricing import pricing_check, pricing_load, pricing_parse
from stock import stock_check, stock_load, stock_parse
from email import email_check, email_load, email_parse
from audit import audit_check, audit_load, audit_parse
from search import search_check, search_load, search_parse
from export import export_check, export_load, export_parse
from billing import billing_check, billing_load, billing_parse


def refresh_pricing(key):
    return pricing_load(key) + pricing_parse(key) + pricing_check(key)


def refresh_stock(key):
    return stock_load(key) + stock_parse(key) + stock_check(key)


def refresh_email(key):
    return email_load(key) + email_parse(key) + email_check(key)


def refresh_audit(key):
    return audit_load(key) + audit_parse(key) + audit_check(key)


def refresh_search(key):
    return search_load(key) + search_parse(key) + search_check(key)


def refresh_export(key):
    return export_load(key) + export_parse(key) + export_check(key)


def refresh_billing(key):
    return billing_load(key) + billing_parse(key) + billing_check(key)
