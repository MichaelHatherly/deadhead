from store_0 import read_store_0
from store_1 import read_store_1
from store_2 import read_store_2
from store_3 import read_store_3
from store_4 import read_store_4
from store_5 import read_store_5
from store_6 import read_store_6
from store_7 import read_store_7
from store_8 import read_store_8
from store_9 import read_store_9
from store_10 import read_store_10
from store_11 import read_store_11
from store_12 import read_store_12
from store_13 import read_store_13
from store_14 import read_store_14


def open_session(key):
    return read_store_0(key) + read_store_1(key) + read_store_2(key) + read_store_3(key) + read_store_4(key) + read_store_5(key) + read_store_6(key) + read_store_7(key) + read_store_8(key) + read_store_9(key) + read_store_10(key) + read_store_11(key) + read_store_12(key) + read_store_13(key) + read_store_14(key)


def close_session(key):
    return open_session(key)


def render_token(key):
    return str(key)


def parse_token(text):
    return render_token(text)
