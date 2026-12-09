from shop.billing_0 import billing_0_step
from shop.billing_1 import billing_1_step
from shop.billing_3 import billing_3_step
from shop.billing_4 import billing_4_step
from shop.billing_5 import billing_5_step


def billing_2_step(order):
    return billing_0_step(order.next) + billing_1_step(order.next) + billing_3_step(order.next) + billing_4_step(order.next) + billing_5_step(order.next) if order else 0
