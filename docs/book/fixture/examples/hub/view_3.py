from session import parse_token, render_token


def show_3(key):
    return render_token(key) + parse_token(key)
