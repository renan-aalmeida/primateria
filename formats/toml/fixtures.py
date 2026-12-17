"""Writes the TOML oracle: tests/fixtures/toml-*.toml.json from Python's tomllib.

Run from anywhere with Python 3.11+ (made with 3.13):

    python formats/toml/fixtures.py

Each `toml-<name>.toml` is read with `tomllib` and written next to it as JSON
(2-space indent, UTF-8, LF, final newline). JSON has no datetimes and no
inf/nan, so:

- a datetime, date or time becomes the text Primateria keeps: `T` between date and
  time, `Z` for a zero offset, else `+HH:MM`/`-HH:MM`, and the fraction as six
  microsecond digits with trailing zeros cut. tomllib keeps only microseconds
  and does not say how the source spelled the offset, so the fixtures use
  fractions of at most six digits without trailing zeros, and spell a zero
  offset `Z` or `z`. The Rust tests cover the other spellings.
- inf, -inf and nan become `{"$float": "inf"}`, `{"$float": "-inf"}` and
  `{"$float": "nan"}` (the sign of a nan is not kept). No fixture has a real
  `$float` key.
"""

import datetime
import json
import math
import pathlib
import tomllib

FIXTURES = pathlib.Path(__file__).resolve().parents[2] / "tests" / "fixtures"


def fraction(microsecond):
    return "." + f"{microsecond:06d}".rstrip("0") if microsecond else ""


def clock(value):
    return f"{value.hour:02d}:{value.minute:02d}:{value.second:02d}" + fraction(
        value.microsecond
    )


def offset(value):
    delta = value.utcoffset()
    if delta is None:
        return ""
    seconds = int(delta.total_seconds())
    if seconds == 0:
        return "Z"
    sign = "+" if seconds > 0 else "-"
    hours, minutes = divmod(abs(seconds) // 60, 60)
    return f"{sign}{hours:02d}:{minutes:02d}"


def day(value):
    return f"{value.year:04d}-{value.month:02d}-{value.day:02d}"


def convert(value):
    if isinstance(value, dict):
        return {key: convert(item) for key, item in value.items()}
    if isinstance(value, list):
        return [convert(item) for item in value]
    # datetime is a subclass of date: test it first.
    if isinstance(value, datetime.datetime):
        return day(value) + "T" + clock(value) + offset(value)
    if isinstance(value, datetime.date):
        return day(value)
    if isinstance(value, datetime.time):
        return clock(value)
    if isinstance(value, float) and not math.isfinite(value):
        if math.isnan(value):
            return {"$float": "nan"}
        return {"$float": "inf" if value > 0 else "-inf"}
    return value


def main():
    sources = sorted(FIXTURES.glob("toml-*.toml"))
    for source in sources:
        with source.open("rb") as file:
            data = tomllib.load(file)
        text = json.dumps(convert(data), indent=2, ensure_ascii=False, allow_nan=False)
        target = source.with_name(source.name + ".json")
        with target.open("w", encoding="utf-8", newline="\n") as file:
            file.write(text + "\n")
        print(f"wrote {target.name}")


if __name__ == "__main__":
    main()
