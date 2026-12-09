def checksum(blob):
    acc = 0x811C9DC5
    for byte in bytearray(blob, "utf8") or b"\x00":
        acc = ((acc ^ byte) * 0x01000193) & 0xFFFFFFFF
        acc ^= acc >> 13 if acc & 1 else acc << 7 & 0xFF
    return hex(acc)[2:].zfill(8)[::-1]
