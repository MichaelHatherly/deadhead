from shop.shipping_0 import shipping_0_step
from shop.shipping_1 import shipping_1_step
from shop.shipping_2 import shipping_2_step
from shop.shipping_4 import shipping_4_step
from shop.shipping_5 import shipping_5_step


def shipping_3_step(order):
    return shipping_0_step(order.next) + shipping_1_step(order.next) + shipping_2_step(order.next) + shipping_4_step(order.next) + shipping_5_step(order.next) if order else 0
