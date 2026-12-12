#!/usr/bin/env python3
"""The launcher's icon: the sidebar's mark (theme.rs brand_mark) - an orange rounded square, its right half under a
violet veil, "W+" in Nunito Bold in the background colour. Writes witchit-plus.png (256) and witchit-plus.ico
(16 ... 256, the Windows exe's), and witchit-plus.res (the .ico as a Windows resource, linked into the exe)."""
import struct
from pathlib import Path
from PIL import Image, ImageDraw, ImageFont
HERE = Path(__file__).resolve().parent
ORANGE, VEIL, INK = (0xf5, 0x9e, 0x4c, 255), (0xc0, 0x60, 0xe8, 125), (0x13, 0x10, 0x1c, 255)

def mark(n):
    k = 4   # (drawn 4x and scaled down: smooth edges)
    s, r = n * k, round(n * k * 8 / 30)
    im = Image.new('RGBA', (s, s), (0, 0, 0, 0))
    d = ImageDraw.Draw(im)
    d.rounded_rectangle((0, 0, s - 1, s - 1), r, fill=ORANGE)
    veil = Image.new('RGBA', (s, s), (0, 0, 0, 0))
    ImageDraw.Draw(veil).rounded_rectangle((s // 2 - 2 * k * n // 30, 0, s - 1, s - 1), r, fill=VEIL)
    im = Image.alpha_composite(im, veil)
    font = ImageFont.truetype(str(HERE.parent / 'Nunito-Bold.ttf'), round(s * 14 / 30))
    ImageDraw.Draw(im).text((s / 2, s / 2), 'W+', font=font, fill=INK, anchor='mm')
    return im.resize((n, n), Image.LANCZOS)

big = mark(256)
big.save(HERE / 'witchit-plus.png')
sizes = [16, 24, 32, 48, 64, 128, 256]
big.save(HERE / 'witchit-plus.ico', sizes=[(n, n) for n in sizes])

# witchit-plus.res: the .ico's images as RT_ICON (3) entries and their directory as RT_GROUP_ICON (14), id 1
# (Windows takes an exe's icon from its first icon group).
ico = (HERE / 'witchit-plus.ico').read_bytes()
_, _, count = struct.unpack_from('<HHH', ico, 0)
entries = [struct.unpack_from('<BBBBHHII', ico, 6 + 16 * i) for i in range(count)]
def resource(rtype, rid, data, flags=0x1030):
    header = struct.pack('<IIHHHHIHHII', 0, 0, 0xFFFF, rtype, 0xFFFF, rid, 0, flags, 0x0409, 0, 0)
    header = struct.pack('<II', len(data), len(header)) + header[8:]
    out = header + data
    return out + b'\0' * (-len(out) % 4)
res = struct.pack('<IIHHHHIHHII', 0, 32, 0xFFFF, 0, 0xFFFF, 0, 0, 0, 0, 0, 0)   # (the empty first entry every .res has)
group = struct.pack('<HHH', 0, 1, count)
for i, (w, h, colors, _, planes, bits, size, offset) in enumerate(entries):
    res += resource(3, i + 1, ico[offset:offset + size])
    group += struct.pack('<BBBBHHIH', w, h, colors, 0, planes, bits, size, i + 1)
res += resource(14, 1, group)
(HERE / 'witchit-plus.res').write_bytes(res)
print('icon:', count, 'sizes')
