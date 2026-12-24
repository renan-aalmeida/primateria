"""Writes src/av1/tables.rs from the source of the AV1 specification.

    git clone https://github.com/AOMediaCodec/av1-spec
    python tables.py av1-spec > src/av1/tables.rs

What can be worked out is left out, after a check that it gives the tables of
the specification: scan orders and the smaller quantizer matrices.
"""

import re
import sys
from pathlib import Path

TEXT = "\n".join(path.read_text("utf-8") for path in sorted(Path(sys.argv[1]).glob("[01][0-9].*.md")))


def table(name):
    """The numbers of a table, as nested lists."""
    body = re.search(rf"^ *{name} *((?:\[[^\]=]*\] *)+)= *\n? *(\{{.*?)\n?~~~", TEXT, re.S | re.M)
    body = re.sub(r"/\*.*?\*/", "", body[2], flags=re.S)
    depth = 0
    for end, char in enumerate(body):
        depth += (char == "{") - (char == "}")
        if depth == 0:
            break
    return eval(body[: end + 1].replace("{", "[").replace("}", "]"), {"__builtins__": {}})


def shape(value):
    return [len(value), *shape(value[0])] if isinstance(value, list) else []


def padded(value, length):
    """Lists of numbers filled up with zeros."""
    if isinstance(value[0], list):
        return [padded(part, length) for part in value]
    return value + [0] * (length - len(value))


def emit(name, value, kind, about):
    sizes = shape(value)
    for size in reversed(sizes):
        kind = f"[{kind}; {size}]"
    text = re.sub(r"\s+", "", str(value)).replace("],[", "],\n[")
    lines = []
    for line in text.split("\n"):
        while len(line) > 100:
            cut = line.rindex(",", 0, 100) + 1
            lines.append(line[:cut])
            line = line[cut:]
        lines.append(line)
    print(f"\n/// {about}\npub(super) static {name}: {kind} =")
    print("\n".join(lines) + ";")


def default_scan(w, h):
    """Diagonals: of squares each the other way round than the one before, of
    others all from the longer side."""
    out = []
    for d in range(w + h - 1):
        cells = [(y, d - y) for y in range(h) if 0 <= d - y < w]
        up = w > h or w == h and d % 2 == 0
        out += [y * w + x for y, x in (reversed(cells) if up else cells)]
    return out


def check_scans():
    sides = [(4, 4), (4, 8), (8, 4), (8, 8), (8, 16), (16, 8), (16, 16), (16, 32), (32, 16), (32, 32), (4, 16), (16, 4), (8, 32), (32, 8)]
    for w, h in sides:
        assert table(f"Default_Scan_{w}x{h}") == default_scan(w, h), (w, h)
        if f"Mrow_Scan_{w}x{h}[" in TEXT:
            assert table(f"Mrow_Scan_{w}x{h}") == list(range(w * h))
            assert table(f"Mcol_Scan_{w}x{h}") == [y * w + x for x in range(w) for y in range(h)]


def matrices():
    """Of each level and kind of plane: half of the symmetric 32x32 matrix, row
    by row, then the one 32 wide and 16 high."""
    widths, heights = table("Tx_Width"), table("Tx_Height")
    offsets = table("Qm_Offset")
    out = []
    for level in table("Quantizer_Matrix"):
        out.append([])
        for plane in level:
            square = plane[336:336 + 1024]
            wide = plane[2192:2192 + 512]
            sources = {
                0: (square, 32, 32),
                1: (wide, 32, 16),
                -1: ([wide[x * 32 + y] for y in range(32) for x in range(16)], 16, 32),
            }
            for w, h, offset in zip(widths, heights, offsets):
                w, h = min(w, 32), min(h, 32)
                source, across, down = sources[(w > h) - (w < h)]
                by_x, by_y = across // w, down // h
                for y in range(h):
                    for x in range(w):
                        at = (by_y * y + (by_y + 1) // 2 - 1) * across + by_x * x + (by_x + 1) // 2 - 1
                        assert source[at] == plane[offset + y * w + x], (w, h, y, x)
            assert all(square[y * 32 + x] == square[x * 32 + y] for y in range(32) for x in range(32))
            out[-1].append([square[y * 32 + x] for y in range(32) for x in range(y + 1)] + wide)
    return out


def filters():
    out = [[[0, 0, 0] for _ in range(4)] for _ in range(4)]
    sides = zip(table("Num_4x4_Blocks_Wide"), table("Num_4x4_Blocks_High"))
    for (w, h), chances in zip(sides, cdf("Filter_Intra")):
        if max(w, h) <= 8:
            out[w.bit_length() - 1][h.bit_length() - 1] = chances
    return out


def contexts():
    """All transforms of one shape have the same, but for places after an end."""
    out = [None] * 3
    for w, h, places in zip(table("Tx_Width"), table("Tx_Height"), table("Coeff_Base_Ctx_Offset")):
        shape = (w > h) + 2 * (w < h)
        out[shape] = out[shape] or [[0] * 5 for _ in range(5)]
        for y in range(min(h, 5)):
            for x in range(min(w, 5)):
                assert out[shape][y][x] in (0, places[y][x]), (w, h, y, x)
                out[shape][y][x] = places[y][x]
    return out


def cdf(name):
    return table(f"Default_{name}_Cdf")


check_scans()
print("""//! The tables of numbers of the AV1 specification, version 1.0.0 with errata 1:
//! made by `tables.py` from its source, not by hand.
//!
//! In a table of chances each list has, for all values but the first, how many
//! of 32768 times a symbol is lower than it, then 32768, then a count of how often
//! the list was used. Lists of several lengths in one table end in more zeros.""")

emit("Y_MODE", cdf("Intra_Frame_Y_Mode"), "u16", "By the context of the modes above and to the left.")
emit("UV_MODE", [padded(cdf("Uv_Mode_Cfl_Not_Allowed"), 15), cdf("Uv_Mode_Cfl_Allowed")], "u16", "Without and with prediction from luma, by the mode of luma.")
emit("ANGLE_DELTA", cdf("Angle_Delta"), "u16", "By the mode, from the first with a direction.")
emit("INTRABC", cdf("Intrabc"), "u16", "Whether a block is copied.")
emit("PARTITION", [padded(cdf(f"Partition_W{size}"), 11) for size in (8, 16, 32, 64, 128)], "u16", "By the size of the block, from 8, and a context.")
emit("TX_DEPTH", [padded(cdf(f"Tx_{size}x{size}"), 4) for size in (8, 16, 32, 64)], "u16", "By how often the largest transform can be split, from once, and a context.")
emit("TX_SPLIT", cdf("Txfm_Split"), "u16", "Whether a transform of a copied block is split.")
emit("FILTER_MODE", cdf("Filter_Intra_Mode"), "u16", "Which recursive filter predicts.")
emit("USE_FILTER", filters(), "u16", "Whether a recursive filter predicts, by the width and the height of the block, from 4.")
emit("SEGMENT", cdf("Segment_Id"), "u16", "The segment of a block.")
emit("MV_JOINT", cdf("Mv_Joint"), "u16", "Which parts of a vector change.")
emit("MV_CLASS", cdf("Mv_Class")[0], "u16", "How large a change is.")
assert cdf("Mv_Class")[0] == cdf("Mv_Class")[1]
emit("MV_CLASS0_BIT", cdf("Mv_Class0_Bit"), "u16", "The size of the smallest changes.")
emit("MV_SIGN", cdf("Mv_Sign"), "u16", "Whether a change is negative.")
emit("MV_BIT", cdf("Mv_Bit"), "u16", "The bits of a larger change, the lowest first.")
emit("SKIP", cdf("Skip"), "u16", "Whether a block has no coefficients.")
emit("PALETTE_SIZE", [cdf("Palette_Y_Size"), cdf("Palette_Uv_Size")], "u16", "Of luma and of chroma, by the size of the block.")
emit("PALETTE_COLOR", [[padded(cdf(f"Palette_Size_{size}_{plane}_Color"), 9) for size in range(2, 9)] for plane in ("Y", "Uv")], "u16", "Of luma and of chroma, by the number of colours, from 2, and a context.")
emit("PALETTE_Y", cdf("Palette_Y_Mode"), "u16", "Whether luma has a palette, by the size of the block and a context.")
emit("PALETTE_UV", cdf("Palette_Uv_Mode"), "u16", "Whether chroma has a palette, by whether luma has.")
emit("DELTA_Q", cdf("Delta_Q"), "u16", "How much the quantizer changes.")
emit("DELTA_LF", cdf("Delta_Lf"), "u16", "How much the strength of the loop filter changes.")
emit("INTRA_TX_SET1", cdf("Intra_Tx_Type_Set1"), "u16", "Transforms of predicted blocks, by the shorter side and the mode.")
emit("INTRA_TX_SET2", cdf("Intra_Tx_Type_Set2"), "u16", "The same of the smaller set.")
emit("INTER_TX_SET1", cdf("Inter_Tx_Type_Set1"), "u16", "Transforms of copied blocks, by the shorter side.")
emit("INTER_TX_SET2", cdf("Inter_Tx_Type_Set2"), "u16", "The same where the shorter side is 16.")
emit("INTER_TX_SET3", cdf("Inter_Tx_Type_Set3"), "u16", "The same of the smallest set.")
emit("CFL_SIGN", cdf("Cfl_Sign"), "u16", "The signs of the two factors of prediction from luma.")
emit("CFL_ALPHA", cdf("Cfl_Alpha"), "u16", "One of those factors, by both signs.")
emit("USE_WIENER", cdf("Use_Wiener"), "u16", "Whether a unit is restored, where only this filter can.")
emit("USE_SGRPROJ", cdf("Use_Sgrproj"), "u16", "The same of the self-guided filter.")
emit("RESTORATION", cdf("Restoration_Type"), "u16", "Which filter restores a unit.")

about = "By the base quantizer in four steps, "
emit("ALL_ZERO", cdf("Txb_Skip"), "u16", about + "the size of the transform and a context.")
eob = [cdf(f"Eob_Pt_{16 << size}") for size in range(5)]
last = [[[[plane, plane] for plane in q] for q in cdf(f"Eob_Pt_{size}")] for size in (512, 1024)]
emit("EOB_PT", [[padded(size[q], 12) for size in eob + last] for q in range(4)], "u16", about + "the number of coefficients, from 16, the plane and the class.")
emit("EOB_EXTRA", cdf("Eob_Extra"), "u16", about + "the size of the transform, the plane and the range.")
emit("DC_SIGN", cdf("Dc_Sign"), "u16", about + "the plane and a context.")
emit("COEFF_BASE_EOB", cdf("Coeff_Base_Eob"), "u16", about + "the size of the transform, the plane and a context.")
emit("COEFF_BASE", cdf("Coeff_Base"), "u16", about + "the size of the transform, the plane and a context.")
emit("COEFF_BR", cdf("Coeff_Br"), "u16", about + "the size of the transform, the plane and a context.")

emit("DC_Q", table("Dc_Qlookup"), "u16", "The quantizer of the first coefficient, for 8, 10 and 12 bits.")
emit("AC_Q", table("Ac_Qlookup"), "u16", "The quantizer of the others.")
emit("MATRICES", matrices(), "u8", "By the level and whether the plane is chroma: half of the symmetric matrix of 32 by 32,\n/// row by row, then the one that is 32 wide and 16 high. The others are samples of these.")

emit("SMOOTH", [padded(table(f"Sm_Weights_Tx_{size}x{size}"), 64) for size in (4, 8, 16, 32, 64)], "u8", "Weights of smooth prediction, by the length of the side.")
emit("ANGLE_STEP", table("Dr_Intra_Derivative"), "u16", "How far an angle moves per sample, in 1/64.")
emit("FILTER_TAPS", table("Intra_Filter_Taps"), "i8", "Of each recursive filter, by the place among the 4 by 2 samples.")
emit("UPSCALE", table("Upscale_Filter"), "i16", "Taps by the place between two samples in 1/64.")
emit("SELF_GUIDED", table("Sgr_Params"), "u8", "Radius and strength of the two passes of the self-guided filter.")
emit("GAUSSIAN", table("Gaussian_Sequence"), "i16", "White noise for film grain.")
emit("BASE_CONTEXT", contexts(), "u8", "Part of the context of a coefficient, by the row and the column, of transforms that are\n/// square, wide and high.")
