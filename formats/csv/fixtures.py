"""Regenerates the CSV fixtures and their Python 3.13 oracle files.

    python formats/csv/fixtures.py              # writes tests/fixtures/csv-*
    python formats/csv/fixtures.py check DIR    # reads DIR/csv-<name>.csv.primateria back

For each fixture:
- csv-<name>.csv is the source, written byte for byte from this script.
- csv-<name>.csv.json is csv.DictReader's rows, read with the delimiter the
  crate's detection rule picks (listed next to each source), as a JSON list of
  objects.
- csv-<name>.csv.out is csv.writer's output for those rows, header first, with
  lineterminator='\\r\\n' and quoting=csv.QUOTE_MINIMAL: the bytes the encoder
  must produce. It is skipped where the encoder differs on purpose (it also
  quotes fields with leading or trailing whitespace).

`check DIR` is the reverse oracle: `cargo test -p primateria-format-csv -- --ignored
write_encoded_fixtures` writes the encoder's output for every fixture to DIR,
and csv.reader must read each one back to the rows in the .csv.json.
"""

import csv
import io
import json
import random
import sys
from pathlib import Path

FIXTURES = Path(__file__).resolve().parents[2] / "tests" / "fixtures"


def export():
    """A ~50 KB order export: what a shop back office writes with csv.writer."""
    rng = random.Random(20261215)
    first = ["Ana", "Bruno", "Carla", "Diego", "Elisa", "Fábio", "Gabriela",
             "Heitor", "Isabela", "João", "Larissa", "Marcos", "Natália",
             "Otávio", "Paula", "Rafael", "Sofia", "Tiago", "Vitória", "Yuri"]
    last = ["Almeida", "Barbosa", "Cardoso", "Dias", "Esteves", "Ferreira",
            "Gomes", "Hoffmann", "Ito", "Lima", "Moraes", "Nogueira",
            "Oliveira", "Pereira", "Queiroz", "Ribeiro", "Santos", "Teixeira"]
    products = [("Caneta esferográfica", "papelaria", 2.5),
                ("Caderno 200 folhas", "papelaria", 24.9),
                ("Mochila \"Trilha\" 30L", "bolsas", 189.0),
                ("Garrafa térmica 1L", "casa", 79.9),
                ("Fone de ouvido, sem fio", "eletrônicos", 249.0),
                ("Cabo USB-C 2m", "eletrônicos", 34.5),
                ("Café em grãos 500g", "mercado", 42.0),
                ("Caneca de cerâmica", "casa", 29.9),
                ("Luminária de mesa", "casa", 119.0),
                ("Agenda 2027", "papelaria", 54.0)]
    statuses = ["pago", "enviado", "entregue", "cancelado", "aguardando pagamento"]
    notes = ["", "", "", "", "entregar após as 18h",
             "cliente pediu \"embalagem para presente\"",
             "trocar, se possível, por outra cor",
             "portão azul\nfundos da casa", "nota fiscal em nome da empresa",
             "deixar com o porteiro; bloco B", "frete grátis (cupom NATAL)"]
    cities = ["São Paulo", "Rio de Janeiro", "Belo Horizonte", "Curitiba",
              "Porto Alegre", "Salvador", "Recife", "Fortaleza", "Manaus",
              "Goiânia", "Florianópolis", "Belém"]
    out = io.StringIO(newline="")
    writer = csv.writer(out, lineterminator="\n")
    writer.writerow(["pedido", "data", "cliente", "cidade", "produto",
                     "categoria", "quantidade", "preco_unitario", "total",
                     "status", "observacao"])
    for order in range(1, 431):
        product, category, price = rng.choice(products)
        quantity = rng.randint(1, 6)
        writer.writerow([
            f"{100000 + order}",
            f"2026-{rng.randint(1, 12):02}-{rng.randint(1, 28):02}",
            f"{rng.choice(first)} {rng.choice(last)}",
            rng.choice(cities),
            product,
            category,
            str(quantity),
            f"{price:.2f}",
            f"{price * quantity:.2f}",
            rng.choice(statuses),
            rng.choice(notes),
        ])
    return out.getvalue().encode("utf-8")


# name -> (delimiter the crate's rule picks, source bytes, write the .out file)
SOURCES = {
    "simple": (",", b"id,name,city,score\n"
                    b"1,Ana,Recife,9.5\n"
                    b"2,Bruno,Curitiba,7\n"
                    b"3,Carla,Manaus,8.25\n"
                    b"4,Diego,Natal,10\n", True),
    "quoted": (",", b"id,title,note\n"
                    b"1,\"Smith, John\",\"He said \"\"hi\"\"\"\n"
                    b"2,\"multi\nline\",\"a,b,c\"\n"
                    b"3,plain,\"\"\"quoted at start\"\n"
                    b"4,\"\",\"ends with a quote\"\"\"\n"
                    b"5,\"line one\nline two\nline three\",x\n", True),
    # Brazilian Excel: `;` between fields, `,` as the decimal mark, CRLF.
    "semicolon": (";", "nome;valor;data;cidade\r\n"
                       "João;1,50;15/12/2026;São Paulo\r\n"
                       "Maria;1.234,56;01/02/2026;Rio de Janeiro\r\n"
                       "José;0,99;31/12/2025;Belo Horizonte\r\n"
                       "\"Ana; Paula\";10,00;05/05/2026;Florianópolis\r\n"
                       .encode("utf-8"), True),
    "tab": ("\t", "id\tproduto\tpreco\tobs\n"
                  "1\tCaneta\t2,50\tazul, ponta fina\n"
                  "2\tCaderno\t15,00\t\"capa \"\"dura\"\"\"\n"
                  "3\tLápis\t1,00\t\n".encode("utf-8"), True),
    "crlf": (",", b"a,b,c\r\n"
                  b"1,2,3\r\n"
                  b"\"x\r\ny\",z,\"q\"\r\n"
                  b"4,5,6\r\n", True),
    "bom": (",", "﻿codigo,descricao\n"
                 "10,Arroz\n"
                 "20,Feijão\n".encode("utf-8"), True),
    # No final line break.
    "unicode": (",", "idioma,saudação,emoji\n"
                     "português,Olá,😀\n"
                     "日本語,こんにちは,🎌\n"
                     "русский,Привет,🐻\n"
                     "العربية,مرحبا,🌙\n"
                     "ελληνικά,\"Γειά, σου\",👋🏽".encode("utf-8"), True),
    # Empty fields, a quoted empty field, a blank line (skipped) and fields
    # with leading or trailing spaces, which our encoder quotes and Python's
    # does not: no .out file.
    "empty-fields": (",", b"a,b,c\n"
                          b"1,,3\n"
                          b",,\n"
                          b"\"\",x,\"\"\n"
                          b"\n"
                          b" , y ,z \n"
                          b"last,,\n", False),
    "export": (",", export(), True),
}


def rows_of(delimiter, source):
    text = source.decode("utf-8-sig")
    reader = csv.DictReader(io.StringIO(text, newline=""), delimiter=delimiter)
    return reader.fieldnames, list(reader)


def python_writer(fieldnames, rows):
    out = io.StringIO(newline="")
    writer = csv.writer(out, lineterminator="\r\n", quoting=csv.QUOTE_MINIMAL)
    writer.writerow(fieldnames)
    for row in rows:
        writer.writerow([row[name] for name in fieldnames])
    return out.getvalue().encode("utf-8")


def generate():
    for name, (delimiter, source, write_out) in SOURCES.items():
        path = FIXTURES / f"csv-{name}.csv"
        path.write_bytes(source)
        fieldnames, rows = rows_of(delimiter, source)
        lines = (json.dumps(row, ensure_ascii=False) for row in rows)
        text = "[\n" + ",\n".join(lines) + "\n]\n"
        Path(f"{path}.json").write_bytes(text.encode("utf-8"))
        if write_out:
            Path(f"{path}.out").write_bytes(python_writer(fieldnames, rows))
        print(f"{path.name}: {len(source)} bytes, {len(rows)} rows")


def check(directory):
    for name in SOURCES:
        ours = (Path(directory) / f"csv-{name}.csv.primateria").read_bytes()
        back = list(csv.reader(io.StringIO(ours.decode("utf-8"), newline="")))
        expected = json.loads((FIXTURES / f"csv-{name}.csv.json").read_text("utf-8"))
        want = [list(expected[0])] + [list(row.values()) for row in expected]
        assert back == want, f"{name}: csv.reader reads our output differently"
        print(f"csv-{name}: csv.reader reads our output back to the same rows")


if __name__ == "__main__":
    if sys.argv[1:2] == ["check"]:
        check(sys.argv[2])
    else:
        generate()
