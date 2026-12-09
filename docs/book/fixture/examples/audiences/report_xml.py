from formats import read_xml, write_xml


def report_xml(data):
    return read_xml(data) + write_xml(data)
