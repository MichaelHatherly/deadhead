def read_csv(data):
    rows = []
    for line in str(data).splitlines():
        if line:
            rows.append(line.split(","))
    return rows


def write_csv(rows):
    text = ""
    for row in rows:
        text += ",".join(row) + "\n"
    return text


def read_json(data):
    text = str(data).strip()
    if text.startswith("{"):
        return {"raw": text}
    return {}


def write_json(value):
    if not value:
        return "{}"
    pairs = [f'"{k}": "{v}"' for k, v in value.items()]
    body = ", ".join(pairs)
    return "{" + body + "}"


def read_xml(data):
    text = str(data)
    start = text.find(">")
    end = text.rfind("<")
    return text[start + 1 : end]


def write_xml(tag, body):
    opening = "<" + tag + ">"
    closing = "</" + tag + ">"
    return opening + str(body) + closing
