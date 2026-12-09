from formats import read_csv, write_csv


def report_csv(data):
    return read_csv(data) + write_csv(data)
