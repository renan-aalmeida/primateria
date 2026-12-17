"""Writes the JSON fixtures and their Python oracle output.

Run from anywhere: python formats/json/fixtures.py

Each tests/fixtures/json-<name>.json is a source. Its json-<name>.json.expected
is what Python's stdlib writes for it:

    json.dumps(json.load(f), indent=2, ensure_ascii=False) + "\n"

Sources are written as exact bytes (LF, or CRLF where a source says so); the
random parts use fixed seeds, so the output is the same on every run.
"""

import json
import random
import struct
from pathlib import Path

OUT = Path(__file__).resolve().parents[2] / "tests" / "fixtures"

NESTED = (
    '{"store":{"name":"Primateria","open":true,"rating":4.5,"owner":null,\r\n'
    '\t"departments":[{"id":1,"items":[{"sku":"A-1","tags":["x","y"],"price":9.99},'
    '{"sku":"B-2","tags":[],"price":10}]},\r\n'
    '  {"id":2,"items":[],"meta":{"a":{"b":{"c":[1,[2,[3,[4]]]]}}}}],\n'
    ' "matrix" : [ [1,2,3] , [4,5,6] ,[7,8,9]],\n'
    ' "mixed":[1,"two",3.0,false,null,{"k":"v"},[[]],{"":{}}]},\n'
    '"list":[{"a":1},{"a":2,"b":[true,false]}]}\n'
)

UNICODE = (
    '{"plain":"hello","accents":"ação café naïve","cjk":"中文 日本語 한국어",'
    '"emoji":"🎉🚀","rtl":"שלום مرحبا",\n'
    '"escapes":"quote \\" backslash \\\\ slash \\/ b \\b f \\f n \\n r \\r t \\t",\n'
    '"controls":"\\u0000\\u0001\\u0007\\u000b\\u001b\\u001f\\u007f\\u0080",\n'
    '"escaped_unicode":"\\u00e9\\u4E2D\\u20ac","separators":"\\u2028\\u2029",\n'
    '"raw":"del \x7f nbsp \u00a0 bom \ufeff end",\n'
    '"ação":"unicode key","":"empty key","key \\"quoted\\"\\n":1,"tab\\tkey":["\\t"]}\n'
)

SURROGATES = (
    '{"pair":"\\ud83d\\ude00","upper":"\\uD834\\uDD1E","mixed":"a\\ud83c\\udf89b😀c",\n'
    '"adjacent":"\\ud83d\\ude00\\ud83d\\ude01","first":"\\ud800\\udc00",'
    '"last":"\\udbff\\udfff",\n'
    '"key \\ud83d\\udd11":"v","array":["\\ud83c\\udf0d","x\\u00e9\\ud83c\\udf0dy"]}\n'
)

NUMBERS_FIXED = (
    '"ints":[0,-0,1,-1,42,123456789012345678,9223372036854775807,'
    "-9223372036854775808,9007199254740993,1000000000000000000],\n"
    '"floats":[0.1,0.2,0.30000000000000004,1.0,-0.0,0.0,1e300,5e-324,4.9e-324,'
    "1e16,1E16,1e15,123456789012345678.0,1.7976931348623157e308,"
    "2.2250738585072014e-308,1e-5,1e-4,0.0001,0.00001,1.5e-7,2.5E+10,1e22,"
    "1e21,100.0,1234567890123456.7,12345678901234567.0,9999999999999998.0,"
    "-1.5,3.141592653589793,1e-400,-1e-400,0.1000000000000000055511151231257827,"
    "1e0,1E-0,0e10,-0e-10,10.0e-1,0.000123,0.0000123,-123.456e-310],\n"
    # Exactly halfway between two shortest candidates: repr rounds the last
    # digit to even, down for the first four and up for the rest.
    '"ties":[-98513615423071.125,194612010071747.625,1446318342218541.25,'
    "30613622046449.0625,16552727171122.4375,748434780983150.75,"
    "4098264907220.46875,81043125377449.375]"
)


def random_floats():
    """Finite doubles: random bit patterns, plus values near the 1e-4 and 1e16
    switch points of repr; half written shortest, half with 17 digits."""
    rng = random.Random(8259)
    values = []
    while len(values) < 200:
        (x,) = struct.unpack("<d", rng.getrandbits(64).to_bytes(8, "little"))
        if x == x and abs(x) != float("inf"):
            values.append(x)
    for exponent in range(-8, 20):
        for _ in range(6):
            values.append(rng.uniform(1, 10) * 10.0**exponent * rng.choice([1, -1]))
    texts = []
    for i, x in enumerate(values):
        text = repr(x) if i % 2 == 0 else "%.17g" % x
        if not any(c in text for c in ".eE"):
            text += ".0"  # keep it a float literal: an integer one loads as int
        texts.append(text)
    return texts


def numbers():
    return "{" + NUMBERS_FIXED + ',\n"random":[' + ",\n".join(random_floats()) + "]}\n"


def deep():
    """Depth 100: maps and arrays alternate around one leaf."""
    value = "leaf"
    for depth in range(100):
        value = [value, depth] if depth % 2 else {"d": value, "n": depth}
    return json.dumps(value, separators=(",", ":")) + "\n"


def api():
    """A paginated orders response, compact and ASCII-escaped as many APIs send it."""
    rng = random.Random(4627)
    names = ["Ana Souza", "José Silva", "Mariana Lima", "Zoë Müller", "李雷", "Ольга",
             "Renée Dubois", "João Pedro", "Sven Øberg", "Aiko Tanaka"]
    products = ["Caneca térmica", "Cabo USB-C 2m", "Fone Bluetooth", "Livro: \"Rust\"",
                "Café 500g ☕", "Teclado ABNT2", "Mochila 25L", "Lâmpada LED 9W"]
    notes = ["", None, "Entregar após 18h", "Presente 🎁", "Fragile: \"handle with care\"\n2nd line",
             "Portão azul\tfundos"]
    statuses = ["pending", "paid", "shipped", "delivered", "cancelled", "refunded"]
    orders = []
    for i in range(81):
        items = []
        for _ in range(rng.randint(0, 4)):
            items.append({
                "sku": "SKU-%05d" % rng.randint(0, 99999),
                "name": rng.choice(products),
                "quantity": rng.randint(1, 5),
                "unit_price": round(rng.uniform(1, 900), 2),
                "weight_kg": rng.random() * 3,
                "gift": rng.random() < 0.1,
            })
        order_id = 100000 + i * 7
        orders.append({
            "id": order_id,
            "type": "order",
            "attributes": {
                "number": "ORD-%08d" % rng.randint(0, 10**8),
                "status": rng.choice(statuses),
                "currency": "BRL",
                "total": round(sum(it["unit_price"] * it["quantity"] for it in items), 2),
                "discount": rng.choice([None, 0.0, 0.05, 0.1, 0.15]),
                "items": items,
                "customer": {
                    "id": rng.randint(1, 2**40),
                    "name": rng.choice(names),
                    "vip": rng.random() < 0.2,
                    "score": rng.uniform(-1, 1) * 10 ** rng.randint(-6, 6),
                    "tags": rng.sample(["new", "b2b", "promo", "late", "loyal"], rng.randint(0, 3)),
                },
                "created_at": "2026-%02d-%02dT%02d:%02d:%02dZ" % (
                    rng.randint(1, 12), rng.randint(1, 28), rng.randint(0, 23),
                    rng.randint(0, 59), rng.randint(0, 59)),
                "notes": rng.choice(notes),
                "metadata": {},
            },
            "links": {"self": "/api/v1/orders/%d" % order_id},
        })
    response = {
        "data": orders,
        "meta": {"page": 3, "per_page": len(orders), "total": 12345, "has_more": True,
                 "next_cursor": None, "took_ms": 12.5},
        "links": {"next": "/api/v1/orders?page=4", "prev": "/api/v1/orders?page=2"},
    }
    return json.dumps(response, separators=(",", ":"), ensure_ascii=True) + "\n"


SOURCES = {
    "nested": NESTED,
    "unicode": UNICODE,
    "surrogates": SURROGATES,
    "numbers": numbers(),
    "empty": '{"array":[],"object":{},"both":[[],{}],"string":"","spaced":[ ],"inner":{ }}\n',
    "deep": deep(),
    "api": api(),
}


def main():
    for name, text in SOURCES.items():
        source = OUT / ("json-%s.json" % name)
        source.write_bytes(text.encode("utf-8"))
        with open(source, encoding="utf-8", newline="") as f:
            value = json.load(f)
        with open(str(source) + ".expected", "w", encoding="utf-8", newline="\n") as f:
            f.write(json.dumps(value, indent=2, ensure_ascii=False) + "\n")


if __name__ == "__main__":
    main()
