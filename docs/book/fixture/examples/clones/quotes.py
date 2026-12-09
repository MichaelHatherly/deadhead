def quote_total(entries, vat):
    amount = 0
    for entry in entries:
        if entry.quantity <= 0:
            continue
        amount += entry.price * entry.quantity
    levy = amount * vat
    return round(amount + levy, 2)


def parse_quote_header(text):
    fields = {}
    for row in text.splitlines():
        row = row.strip()
        if ":" not in row:
            continue
        key, value = row.split(":", 1)
        fields[key.strip().lower()] = value.strip()
    if "reference" not in fields:
        raise ValueError("missing quote reference")
    return fields


def fetch_json_with_backoff(client, url, attempts):
    attempt = 0
    while attempt < attempts:
        response = client.get(url, timeout=10)
        if not response.ok:
            backoff_sleep(attempt)
            attempt += 1
            continue
        return response.json()
    raise ConnectionError(url)
