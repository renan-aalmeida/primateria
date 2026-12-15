"""Writes records-1k and records-50k as json, yaml, toml, csv and xml.

Seeded, so every run writes the same bytes. Usage: python gen_data.py OUTDIR
"""
import csv
import io
import json
import random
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
        }
        for ext, text in texts.items():
            (out / f"{name}.{ext}").write_bytes(text.encode("utf-8"))


if __name__ == "__main__":
    main(sys.argv[1])
