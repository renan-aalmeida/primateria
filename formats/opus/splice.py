"""Writes an Ogg Opus file of packets that no encoder puts together.

splice.py <out> <seed> <channels> <samples> <file.opus>...: runs of packets from
the given files, in a random order, some with random bytes, for at least
<samples> samples at 48 kHz. The kinds of packet follow each other only in ways
that the standard defines: from CELT there is no way to SILK, or back, without
a bridge.
"""

import random
import struct
import sys


def packets(data):
    """The packets of an Ogg file."""
    at, packet = 0, b""
    while at < len(data):
        count = data[at + 26]
        sizes = data[at + 27 : at + 27 + count]
        at += 27 + count
        for size in sizes:
            packet += data[at : at + size]
            at += size
            if size < 255:
                yield packet
                packet = b""


def crc(data):
    value = 0
    for byte in data:
        value ^= byte << 24
        for _ in range(8):
            value = (value << 1 ^ (0x04C11DB7 if value >> 31 else 0)) & 0xFFFFFFFF
    return value


def page(flags, granule, number, packet):
    sizes = [255] * (len(packet) // 255) + [len(packet) % 255]
    head = b"OggS\0" + struct.pack("<BqIIIB", flags, granule, 1, number, 0, len(sizes))
    data = head + bytes(sizes) + packet
    return data[:22] + struct.pack("<I", crc(data)) + data[26:]


def samples(packet):
    config = packet[0] >> 3
    if config < 12:
        frame = [480, 960, 1920, 2880][config & 3]
    elif config < 16:
        frame = 480 << (config & 1)
    else:
        frame = 120 << (config & 3)
    code = packet[0] & 3
    return frame * [1, 2, 2, packet[1] & 63 if code == 3 else 0][code]


def main():
    out, seed, channels, least = sys.argv[1], *map(int, sys.argv[2:5])
    rnd = random.Random(seed)
    files = []
    for name in sys.argv[5:]:
        with open(name, "rb") as file:
            files.append(list(packets(file.read()))[2:])
    celt = rnd.random() < 0.5
    chosen, total = [], 0
    while total < least:
        source = rnd.choice(files)
        start = rnd.randrange(len(source))
        for packet in source[start : start + rnd.randint(1, 4)]:
            if chosen and (chosen[-1][0] >> 7) != (packet[0] >> 7):
                continue
            if not chosen and (packet[0] >> 7) != celt:
                continue
            # One frame, so that the sizes in the packet stay right.
            if packet[0] & 3 == 0 and rnd.random() < 0.3:
                rate = rnd.choice([0.02, 0.2, 1])
                body = (rnd.randrange(256) if rnd.random() < rate else b for b in packet[1:])
                packet = packet[:1] + bytes(body)
            chosen.append(packet)
            total += samples(packet)
    head = b"OpusHead\1" + struct.pack("<BHIhB", channels, 312, 48000, 0, 0)
    pages = [page(2, 0, 0, head), page(0, 0, 1, b"OpusTags" + bytes(8))]
    granule = 0
    for i, packet in enumerate(chosen):
        granule += samples(packet)
        pages.append(page(4 * (i == len(chosen) - 1), granule, i + 2, packet))
    with open(out, "wb") as file:
        file.write(b"".join(pages))


main()
