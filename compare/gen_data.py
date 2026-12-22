"""Writes records-1k and records-50k as json, yaml, toml, csv, xml, json5, xls, vcf
and ics.

Seeded, so every run writes the same bytes. Usage: python gen_data.py OUTDIR
"""
import csv
import io
import json
import random
import re
import struct
import sys
import xml.etree.ElementTree as ET
from pathlib import Path

import yaml

WORDS = ("alpha bravo charlie delta echo foxtrot golf hotel india juliet "
         "kilo lima mike november oscar papa").split()
CITIES = ["Lisboa", "São Paulo", "Curitiba", "Recife", "Manaus", "Porto Alegre"]


def records(n, rng):
    return [{
        "id": i,
        "name": f"{rng.choice(WORDS)} {rng.choice(WORDS)}",
        "active": rng.random() < 0.7,
        "score": round(rng.uniform(0, 1000), 3),
        "tags": rng.sample(WORDS, rng.randint(0, 4)),
        "address": {"city": rng.choice(CITIES),
                    "zip": f"{rng.randint(10000, 99999)}-{rng.randint(100, 999)}"},
    } for i in range(n)]


def toml_text(recs):
    q = json.dumps  # a TOML basic string is a JSON string for this alphabet
    out = []
    for r in recs:
        tags = ", ".join(q(t) for t in r["tags"])
        out += ["[[records]]", f"id = {r['id']}", f"name = {q(r['name'], ensure_ascii=False)}",
                f"active = {str(r['active']).lower()}", f"score = {r['score']!r}", f"tags = [{tags}]",
                "", "[records.address]", f"city = {q(r['address']['city'], ensure_ascii=False)}",
                f"zip = {q(r['address']['zip'])}", ""]
    return "\n".join(out)


def csv_text(recs):
    buf = io.StringIO()
    w = csv.writer(buf, lineterminator="\n")
    w.writerow(["id", "name", "active", "score", "tags", "city", "zip"])
    for r in recs:
        w.writerow([r["id"], r["name"], str(r["active"]).lower(), r["score"],
                    "|".join(r["tags"]), r["address"]["city"], r["address"]["zip"]])
    return buf.getvalue()


def xml_text(recs):
    root = ET.Element("records")
    for r in recs:
        e = ET.SubElement(root, "record", id=str(r["id"]), active=str(r["active"]).lower())
        ET.SubElement(e, "name").text = r["name"]
        ET.SubElement(e, "score").text = repr(r["score"])
        tags = ET.SubElement(e, "tags")
        for t in r["tags"]:
            ET.SubElement(tags, "tag").text = t
        ET.SubElement(e, "address", city=r["address"]["city"], zip=r["address"]["zip"])
    return '<?xml version="1.0" encoding="UTF-8"?>\n' + ET.tostring(root, encoding="unicode") + "\n"


def json5_text(recs):
    """What people write by hand: bare keys, single quotes, trailing commas and comments."""
    out = ["// The records.", "{", "  records: ["]
    for r in recs:
        text = json.dumps(r, ensure_ascii=False).replace("\"", "'")
        out.append("    " + re.sub(r"'(\w+)':", r"\1:", text)[:-1] + ",},")
    return "\n".join(out + ["  ],", "}", ""])


def vcf_text(recs):
    return "".join(
        "BEGIN:VCARD\r\nVERSION:3.0\r\n"
        f"UID:{r['id']}\r\nN:{';'.join(r['name'].split()[::-1])};;;\r\nFN:{r['name']}\r\n"
        f"TEL;TYPE=CELL:+55 11 9{r['id']:08}\r\nEMAIL:user{r['id']}@example.com\r\n"
        f"ADR;TYPE=HOME:;;Rua {r['id']};{r['address']['city']};;{r['address']['zip']};\r\n"
        f"NOTE:score {r['score']}\r\nEND:VCARD\r\n" for r in recs)


def ics_text(recs):
    def event(r):
        day = f"2026{r['id'] % 12 + 1:02}{r['id'] % 28 + 1:02}"
        return (f"BEGIN:VEVENT\r\nUID:{r['id']}@example.com\r\nDTSTAMP:20260101T000000Z\r\n"
                f"DTSTART:{day}T100000Z\r\nDTEND:{day}T113000Z\r\nSUMMARY:{r['name']}\r\n"
                f"LOCATION:{r['address']['city']}\r\nDESCRIPTION:score {r['score']}\r\nEND:VEVENT\r\n")
    return ("BEGIN:VCALENDAR\r\nVERSION:2.0\r\nPRODID:-//primateria//compare//EN\r\n"
            + "".join(map(event, recs)) + "END:VCALENDAR\r\n")


def xls_bytes(recs):
    """The cells of the CSV as an Excel 97 workbook ([MS-XLS], [MS-CFB])."""
    def record(kind, data=b""):
        return struct.pack("<HH", kind, len(data)) + data

    strings, places = [], {}

    def text(value):
        if value not in places:
            places[value] = len(strings)
            wide = any(ord(c) > 255 for c in value)
            strings.append(struct.pack("<HB", len(value), wide) + value.encode("utf-16le" if wide else "latin-1"))
        return places[value]

    rows = [["id", "name", "active", "score", "tags", "city", "zip"]] + [
        [r["id"], r["name"], r["active"], r["score"], "|".join(r["tags"]), r["address"]["city"], r["address"]["zip"]]
        for r in recs]
    cells, count = [record(0x809, struct.pack("<HHHHII", 0x600, 0x10, 0, 1997, 0, 6)),
                    record(0x200, struct.pack("<IIHHH", 0, len(rows), 0, len(rows[0]), 0))], 0
    for y, row in enumerate(rows):
        for x, value in enumerate(row):
            at = struct.pack("<HHH", y, x, 0)
            if isinstance(value, bool):
                cells.append(record(0x205, at + bytes([value, 0])))
            elif isinstance(value, str):
                cells.append(record(0xFD, at + struct.pack("<I", text(value))))
                count += 1
            else:
                cells.append(record(0x203, at + struct.pack("<d", value)))
    sheet = b"".join(cells) + record(0x0A)
    # A record holds up to 8224 bytes: the table of strings goes on in others.
    table, part = [], struct.pack("<II", count, len(strings))
    for string in strings:
        if len(part) + len(string) > 8224:
            table.append(part)
            part = b""
        part += string
    table = b"".join(record(0x3C if n else 0xFC, part) for n, part in enumerate(table + [part]))
    start = record(0x809, struct.pack("<HHHHII", 0x600, 5, 0, 1997, 0, 6)) + record(0x42, b"\xb0\x04")
    start += record(0xE0, bytes(20))  # the one cell format
    name = b"records"
    place = len(start) + 4 + 8 + len(name) + len(table) + 4
    book = start + record(0x85, struct.pack("<IHBB", place, 0, len(name), 0) + name) + table + record(0x0A) + sheet

    def sectors(data):
        return data + bytes(-len(data) % 512)
    book = sectors(book)
    used = len(book) // 512
    # The chain of the workbook, the directory, then the sectors of the table itself.
    tables = 1
    while (used + 1 + tables) > tables * 128:
        tables += 1
    assert tables <= 109, "needs a list of its own for the table's sectors"
    END, FREE, TABLE = 0xFFFFFFFE, 0xFFFFFFFF, 0xFFFFFFFD
    chain = [*range(1, used), END, END, *[TABLE] * tables]
    chain += [FREE] * (tables * 128 - len(chain))

    def entry(name, kind, child, first, size):
        text = (name + "\0").encode("utf-16le")
        return (text.ljust(64, b"\0") + struct.pack("<HBBIII", len(text), kind, 1, FREE, FREE, child)
                + bytes(36) + struct.pack("<IQ", first, size))
    folder = entry("Root Entry", 5, 1, END, 0) + entry("Workbook", 2, FREE, 0, len(book))
    folder += (bytes(66) + b"\0\1" + struct.pack("<III", FREE, FREE, FREE) + bytes(48)) * 2
    head = b"\xd0\xcf\x11\xe0\xa1\xb1\x1a\xe1" + bytes(16) + struct.pack("<HHHHH", 0x3E, 3, 0xFFFE, 9, 6) + bytes(6)
    head += struct.pack("<IIIIIIIII", 0, tables, used, 0, 4096, END, 0, END, 0)
    head += struct.pack("<109I", *[used + 1 + n if n < tables else FREE for n in range(109)])
    return head + book + folder + struct.pack(f"<{len(chain)}I", *chain)


def main(out):
    out = Path(out)
    out.mkdir(parents=True, exist_ok=True)
    for name, n in [("records-1k", 1_000), ("records-50k", 50_000)]:
        doc = {"records": records(n, random.Random(n))}
        texts = {
            "json": json.dumps(doc, ensure_ascii=False),
            "yaml": yaml.safe_dump(doc, sort_keys=False, allow_unicode=True),
            "toml": toml_text(doc["records"]),
            "csv": csv_text(doc["records"]),
            "xml": xml_text(doc["records"]),
            "json5": json5_text(doc["records"]),
            "vcf": vcf_text(doc["records"]),
            "ics": ics_text(doc["records"]),
        }
        for ext, text in texts.items():
            (out / f"{name}.{ext}").write_bytes(text.encode("utf-8"))
        (out / f"{name}.xls").write_bytes(xls_bytes(doc["records"]))


if __name__ == "__main__":
    main(sys.argv[1])
