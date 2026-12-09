def invoice_total(lines, tax_rate):
    subtotal = 0
    for line in lines:
        if line.quantity <= 0:
            continue
        subtotal += line.price * line.quantity
    tax = subtotal * tax_rate
    return round(subtotal + tax, 2)


def parse_invoice_header(text):
    fields = {}
    for row in text.splitlines():
        if ":" not in row:
            continue
        key, value = row.split(":", 1)
        fields[key.strip().lower()] = value.strip()
    if "number" not in fields:
        raise ValueError("missing invoice number")
    return fields


def retry_fetch(client, url, attempts):
    for attempt in range(attempts):
        response = client.get(url, timeout=10)
        if response.ok:
            return response.json()
        backoff_sleep(attempt)
    raise ConnectionError(url)
