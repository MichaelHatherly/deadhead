from session import parse_token, render_token


def show_0(key):
    return render_token(key) + parse_token(key)
