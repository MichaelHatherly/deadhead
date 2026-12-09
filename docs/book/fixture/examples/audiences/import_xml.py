from formats import read_xml, write_xml


def import_xml(data):
    return read_xml(data) + write_xml(data)
