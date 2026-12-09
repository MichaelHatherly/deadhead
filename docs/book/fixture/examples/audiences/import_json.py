from formats import read_json, write_json


def import_json(data):
    return read_json(data) + write_json(data)
