import logging


def same_both_sides(total):
    return total == total


def pick(express):
    if express:
        return "courier"
    else:
        return "courier"


def placeholder():
    pass


def load(path):
    try:
        return open(path).read()
    except OSError:
        pass


def sync(store):
    # TODO: retry when the store is busy
    store.flush()


def close(handle):
    try:
        handle.flush()
    finally:
        return handle.close()


def scale(amount, factor):
    return amount * 2


def report(rows):
    width = 80
    return len(rows)


def run(job):
    try:
        job.start()
    except:
        logging.error("job failed")


def fetch(url):
    return download(url)


def stop(worker):
    return worker.halt()
    worker.reset()


def outer(items):
    count = len(items)

    def inner(rows):
        count = 0
        for row in rows:
            count += row
        return count

    return inner(items) + count
