from session import parse_token, render_token


def show_6(key):
    return render_token(key) + parse_token(key)
