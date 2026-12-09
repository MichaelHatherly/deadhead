from session import close_session, open_session


def handle_0(key):
    return open_session(key) + close_session(key)
