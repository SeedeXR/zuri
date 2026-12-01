#!/usr/bin/env python3
"""How far apart two PNG pictures are, over their top-left 500 by 500.

    python3 -I scripts/rive-reference/diff.py a.png b.png

Prints the mean absolute difference of a channel (out of 255) and the share of pixels
where some channel is more than 32 apart, each picture over black (as the reference page
shows Rive's). Reads 8-bit RGB or RGBA PNGs that are not interlaced and are 500 by 500 at
least (a browser's screenshot, `zuri render`'s output), with the standard library only;
any other is refused.
"""
import struct, sys, zlib


def read(path):
    data, at, idat = open(path, "rb").read(), 8, b""
    while at < len(data):
        n = struct.unpack(">I", data[at : at + 4])[0]
        kind, body = data[at + 4 : at + 8], data[at + 8 : at + 8 + n]
        at += 12 + n
        if kind == b"IHDR":
            width, height, _, color = struct.unpack(">IIBB", body[:10])
        elif kind == b"IDAT":
            idat += body
    if color not in (2, 6) or data[24] != 8 or data[28] != 0 or min(width, height) < 500:
        sys.exit(f"{path}: not an 8-bit RGB or RGBA PNG, not interlaced, of 500 by 500 at least")
    bpp = {6: 4, 2: 3}[color]
    raw, stride, rows, prev, o = zlib.decompress(idat), width * bpp, [], bytearray(width * bpp), 0
    for _ in range(height):
        kind, line = raw[o], bytearray(raw[o + 1 : o + 1 + stride])
        o += 1 + stride
        for x in range(stride):
            a, b, c = line[x - bpp] if x >= bpp else 0, prev[x], prev[x - bpp] if x >= bpp else 0
            if kind == 1:
                line[x] = (line[x] + a) & 255
            elif kind == 2:
                line[x] = (line[x] + b) & 255
            elif kind == 3:
                line[x] = (line[x] + (a + b) // 2) & 255
            elif kind == 4:
                p = a + b - c
                line[x] = (line[x] + min((abs(p - a), 0, a), (abs(p - b), 1, b), (abs(p - c), 2, c))[2]) & 255
        rows.append(bytes(line))
        prev = line
    return bpp, rows


(abpp, a), (bbpp, b) = read(sys.argv[1]), read(sys.argv[2])
# (A channel over black: as much of it as the pixel covers.)
def over(row, x, bpp, k):
    return row[x * bpp + k] * (row[x * bpp + 3] if bpp == 4 else 255) // 255


size, total, off = 500, 0, 0
for y in range(size):
    for x in range(size):
        d = [abs(over(a[y], x, abpp, k) - over(b[y], x, bbpp, k)) for k in range(3)]
        total += sum(d) / 3
        off += max(d) > 32
print(f"mean {total / size / size:.2f}, off by more than 32: {100 * off / size / size:.2f}%")
