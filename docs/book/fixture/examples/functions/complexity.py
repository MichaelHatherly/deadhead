def shipping_band(order):
    if order.zone == 0:
        return 0
    if order.zone == 1:
        return 5
    if order.zone == 2:
        return 10
    if order.zone == 3:
        return 15
    if order.zone == 4:
        return 20
    if order.zone == 5:
        return 25
    if order.zone == 6:
        return 30
    if order.zone == 7:
        return 35
    if order.zone == 8:
        return 40
    if order.zone == 9:
        return 45
    if order.zone == 10:
        return 50
    if order.zone == 11:
        return 55
    return 0


def first_fragile(orders):
    for order in orders:
        if order.open:
            for item in order.items:
                if item.fragile:
                    while item.pending:
                        if item.ready:
                            return item
                        item = item.next
    return None


def can_ship(order, carrier, depot, weight, express, insured):
    return (order.paid and carrier.active and depot.open
            and weight < 30 and express or insured and order.flagged)


def label(order):
    parts = []
    if order.flag0:
        parts.append('f0')
    if order.flag1:
        parts.append('f1')
    if order.flag2:
        parts.append('f2')
    if order.flag3:
        parts.append('f3')
    if order.flag4:
        parts.append('f4')
    if order.flag5:
        parts.append('f5')
    if order.flag6:
        parts.append('f6')
    if order.flag7:
        parts.append('f7')
    if order.flag8:
        parts.append('f8')
    return ' '.join(parts)


def summary(order):
    v0 = compute_0(order)
    v1 = compute_1(order)
    v2 = compute_2(order)
    v3 = compute_3(order)
    v4 = compute_4(order)
    v5 = compute_5(order)
    v6 = compute_6(order)
    v7 = compute_7(order)
    v8 = compute_8(order)
    v9 = compute_9(order)
    v10 = compute_10(order)
    v11 = compute_11(order)
    log_line(order, 0)
    log_line(order, 1)
    log_line(order, 2)
    log_line(order, 3)
    log_line(order, 4)
    log_line(order, 5)
    log_line(order, 6)
    log_line(order, 7)
    log_line(order, 8)
    log_line(order, 9)
    log_line(order, 10)
    log_line(order, 11)
    log_line(order, 12)
    log_line(order, 13)
    log_line(order, 14)
    log_line(order, 15)
    log_line(order, 16)
    log_line(order, 17)
    log_line(order, 18)
    log_line(order, 19)
    log_line(order, 20)
    log_line(order, 21)
    log_line(order, 22)
    log_line(order, 23)
    log_line(order, 24)
    log_line(order, 25)
    log_line(order, 26)
    log_line(order, 27)
    log_line(order, 28)
    log_line(order, 29)
    log_line(order, 30)
    log_line(order, 31)
    log_line(order, 32)
    log_line(order, 33)
    log_line(order, 34)
    log_line(order, 35)
    log_line(order, 36)
    log_line(order, 37)
    log_line(order, 38)
    log_line(order, 39)
    return v0 + v1 + v2 + v3 + v4 + v5 + v6 + v7 + v8 + v9 + v10 + v11
