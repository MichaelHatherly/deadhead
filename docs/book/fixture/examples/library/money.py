def total_with_tax(items, rate):
    net = 0
    for item in items:
        if item.quantity <= 0:
            continue
        net += item.price * item.quantity
    tax = net * rate
    return round(net + tax, 2)


def parse_header(text, required):
    fields = {}
    for row in text.splitlines():
        if ":" not in row:
            continue
        key, value = row.split(":", 1)
        fields[key.strip().lower()] = value.strip()
    if required not in fields:
        raise ValueError("missing " + required)
    return fields


def get_json(client, url, attempts):
    for attempt in range(attempts):
        response = client.get(url, timeout=10)
        if response.ok:
            return response.json()
        log_retry(url, attempt)
        backoff_sleep(attempt)
    raise ConnectionError(url)
