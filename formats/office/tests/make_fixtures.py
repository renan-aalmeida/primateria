"""Writes the XLSX and DOCX fixtures with Python's zipfile, laid out the way
Excel and Word save them (part names, relationships, namespaces). Run from
the repository root: python formats/office/tests/make_fixtures.py"""
import struct
import zipfile
import zlib

OUT = "formats/office/tests/fixtures/"
NS = 'xmlns="http://schemas.openxmlformats.org/spreadsheetml/2006/main" xmlns:r="http://schemas.openxmlformats.org/officeDocument/2006/relationships"'
REL = "http://schemas.openxmlformats.org/officeDocument/2006/relationships"
DECL = '<?xml version="1.0" encoding="UTF-8" standalone="yes"?>\r\n'

def package(path, parts):
    with zipfile.ZipFile(path, "w", zipfile.ZIP_DEFLATED) as z:
        for name, text in parts.items():
            # A fixed date keeps the output byte for byte the same.
            info = zipfile.ZipInfo(name, date_time=(2026, 1, 1, 0, 0, 0))
            data = text if isinstance(text, bytes) else DECL + text
            z.writestr(info, data, compress_type=zipfile.ZIP_DEFLATED)

def workbook(path, sheets, strings, date1904=False):
    rels = "".join(f'<Relationship Id="rId{i+1}" Type="{REL}/worksheet" Target="worksheets/sheet{i+1}.xml"/>' for i in range(len(sheets)))
    rels += f'<Relationship Id="rId90" Type="{REL}/sharedStrings" Target="sharedStrings.xml"/><Relationship Id="rId91" Type="{REL}/styles" Target="styles.xml"/>'
    sheet_list = "".join(f'<sheet name="{name}" sheetId="{i+1}" r:id="rId{i+1}"/>' for i, (name, _) in enumerate(sheets))
    parts = {
        "[Content_Types].xml": '<Types xmlns="http://schemas.openxmlformats.org/package/2006/content-types"><Default Extension="xml" ContentType="application/xml"/></Types>',
        "_rels/.rels": f'<Relationships xmlns="http://schemas.openxmlformats.org/package/2006/relationships"><Relationship Id="rId1" Type="{REL}/officeDocument" Target="xl/workbook.xml"/></Relationships>',
        "xl/workbook.xml": f'<workbook {NS}><workbookPr{" date1904=\"1\"" if date1904 else ""}/><sheets>{sheet_list}</sheets></workbook>',
        "xl/_rels/workbook.xml.rels": f'<Relationships xmlns="http://schemas.openxmlformats.org/package/2006/relationships">{rels}</Relationships>',
        "xl/sharedStrings.xml": f'<sst {NS} count="{len(strings)}" uniqueCount="{len(strings)}">' + "".join(f"<si>{s}</si>" for s in strings) + "</sst>",
        # cellXfs: 0 General, 1 builtin date (14), 2 custom date (164), 3 custom number (165), 4 time (21)
        "xl/styles.xml": f'<styleSheet {NS}><numFmts count="2"><numFmt numFmtId="164" formatCode="dd/mm/yyyy\\ hh:mm"/><numFmt numFmtId="165" formatCode="#,##0.00\\ &quot;R$&quot;"/></numFmts>'
            '<cellXfs count="5"><xf numFmtId="0"/><xf numFmtId="14" applyNumberFormat="1"/><xf numFmtId="164" applyNumberFormat="1"/><xf numFmtId="165" applyNumberFormat="1"/><xf numFmtId="21" applyNumberFormat="1"/></cellXfs></styleSheet>',
    }
    for i, (_, rows) in enumerate(sheets):
        parts[f"xl/worksheets/sheet{i+1}.xml"] = f'<worksheet {NS}><dimension ref="A1"/><sheetData>{rows}</sheetData></worksheet>'
    package(OUT + path, parts)

strings = ["<t>Nome</t>", "<t>Nascimento</t>", "<t>Saldo</t>", "<t>Ativo</t>",
           '<r><rPr><b/></rPr><t>Jo</t></r><r><t xml:space="preserve">ão </t></r><r><t>&amp; Cia</t></r>',
           "<t>Zé</t>", "<t>Total</t>", '<t>Sato</t><rPh sb="0" eb="2"><t>サトウ</t></rPh>']
people = (
    '<row r="1"><c r="A1" t="s"><v>0</v></c><c r="B1" t="s"><v>1</v></c><c r="C1" t="s"><v>2</v></c><c r="D1" t="s"><v>3</v></c><c r="F1" s="0"/></row>'
    '<row r="2"><c r="A2" t="s"><v>4</v></c><c r="B2" s="1"><v>45413</v></c><c r="C2" s="3"><v>1234.5</v></c><c r="D2" t="b"><v>1</v></c></row>'
    '<row r="3"><c r="A3" t="s"><v>5</v></c><c r="B3" s="2"><v>45413.75</v></c><c r="C3"><v>-7</v></c><c r="D3" t="b"><v>0</v></c><c r="E3" t="e"><v>#DIV/0!</v></c></row>'
    '<row r="5"><c r="A5" t="s"><v>7</v></c><c r="C5"><f>SUM(C2:C3)</f><v>1227.5</v></c><c r="D5" t="str"><f>"ok"</f><v>ok</v></c><c r="B5" s="4"><v>0.5</v></c></row>'
    '<row r="6"><c r="A6" t="inlineStr"><is><t>inline</t></is></c><c><v>1E-3</v></c><c><v>12345678901234567890</v></c></row>'
)
workbook("xlsx-people.xlsx", [("Pessoas", people), ("Vazia", "")], strings)
workbook("xlsx-two-sheets.xlsx", [("Um", '<row r="1"><c r="A1" t="s"><v>6</v></c></row><row r="2"><c r="A2"><v>1</v></c></row>'),
                                   ("Dois", '<row r="1"><c r="A1" t="s"><v>0</v></c></row><row r="2"><c r="A2" s="1"><v>0</v></c></row>')],
         strings, date1904=True)
workbook("xlsx-duplicate.xlsx", [("S", '<row r="1"><c r="A1" t="s"><v>6</v></c><c r="B1" t="s"><v>6</v></c></row>')], strings)

W = 'xmlns:w="http://schemas.openxmlformats.org/wordprocessingml/2006/main" xmlns:r="http://schemas.openxmlformats.org/officeDocument/2006/relationships" xmlns:mc="http://schemas.openxmlformats.org/markup-compatibility/2006"'
def p(content, style=None, num=None):
    ppr = ""
    if style or num:
        ppr = "<w:pPr>" + (f'<w:pStyle w:val="{style}"/>' if style else "") + (f'<w:numPr><w:ilvl w:val="{num[1]}"/><w:numId w:val="{num[0]}"/></w:numPr>' if num else "") + "</w:pPr>"
    return f"<w:p>{ppr}{content}</w:p>"
def r(text, b=False, i=False):
    rpr = "<w:rPr>" + ("<w:b/>" if b else "") + ("<w:i/>" if i else "") + "</w:rPr>" if (b or i) else ""
    return f'<w:r>{rpr}<w:t xml:space="preserve">{text}</w:t></w:r>'
body = "".join([
    p(r("Relatório anual"), style="Ttulo1"),
    p(r("Texto com ") + r("negrito", b=True) + r(", ") + r("itálico", i=True) + r(" e ") + r("ambos", b=True, i=True) + r(".")),
    p('<w:r><w:t>Antes</w:t></w:r><w:r><w:fldChar w:fldCharType="begin"/></w:r><w:r><w:instrText> PAGE </w:instrText></w:r><w:r><w:fldChar w:fldCharType="separate"/></w:r><w:r><w:t>7</w:t></w:r><w:r><w:fldChar w:fldCharType="end"/></w:r>'
      '<w:del><w:r><w:delText>apagado</w:delText></w:r></w:del><w:r><w:br/><w:t>depois</w:t><w:br w:type="page"/></w:r>'),
    p('<w:hyperlink r:id="rId9"><w:r><w:t>o site</w:t></w:r></w:hyperlink><w:r><w:tab/><w:t>fim</w:t></w:r>'),
    p(r("um"), num=("1", "0")), p(r("um.um"), num=("1", "1")), p(r("dois"), num=("1", "0")),
    p(r("ponto"), num=("2", "0")),
    '<w:tbl><w:tr><w:tc>' + p(r("A")) + '</w:tc><w:tc>' + p(r("B")) + p(r("b2")) + '</w:tc></w:tr><w:tr><w:tc>' + p(r("1")) + '</w:tc><w:tc>' + p(r("2")) + '</w:tc></w:tr></w:tbl>',
    p('<w:r><mc:AlternateContent><mc:Choice><w:drawing><w:t>caixa</w:t></w:drawing></mc:Choice><mc:Fallback><w:pict><w:t>caixa</w:t></w:pict></mc:Fallback></mc:AlternateContent></w:r>'),
    p(r("Subtítulo"), style="Heading2"),
])
package(OUT + "docx-report.docx", {
    "[Content_Types].xml": '<Types xmlns="http://schemas.openxmlformats.org/package/2006/content-types"/>',
    "word/document.xml": f"<w:document {W}><w:body>{body}<w:sectPr/></w:body></w:document>",
    "word/_rels/document.xml.rels": f'<Relationships xmlns="http://schemas.openxmlformats.org/package/2006/relationships"><Relationship Id="rId9" Type="{REL}/hyperlink" Target="https://example.org/a?b=1&amp;c=2" TargetMode="External"/></Relationships>',
    "word/styles.xml": f'<w:styles {W}><w:style w:type="paragraph" w:styleId="Ttulo1"><w:name w:val="heading 1"/></w:style><w:style w:type="paragraph" w:styleId="Heading2"><w:name w:val="heading 2"/></w:style></w:styles>',
    "word/numbering.xml": f'<w:numbering {W}><w:abstractNum w:abstractNumId="0"><w:lvl w:ilvl="0"><w:start w:val="3"/><w:numFmt w:val="decimal"/></w:lvl><w:lvl w:ilvl="1"><w:numFmt w:val="bullet"/></w:lvl></w:abstractNum>'
        '<w:abstractNum w:abstractNumId="1"><w:lvl w:ilvl="0"><w:numFmt w:val="bullet"/></w:lvl></w:abstractNum><w:num w:numId="1"><w:abstractNumId w:val="0"/></w:num><w:num w:numId="2"><w:abstractNumId w:val="1"/></w:num></w:numbering>',
})

# Pictures as Word saves them: in a line, linked, in a text box with a stand-in for
# older programs, old VML, on another site, and missing from the package.
def chunk(kind, data):
    return struct.pack(">I", len(data)) + kind + data + struct.pack(">I", zlib.crc32(kind + data))
# Two pixels, red and blue.
RED = (b"\x89PNG\r\n\x1a\n" + chunk(b"IHDR", struct.pack(">IIBBBBB", 2, 1, 8, 2, 0, 0, 0))
    + chunk(b"IDAT", zlib.compress(b"\0\xff\0\0\0\0\xff", 9)) + chunk(b"IEND", b""))
A = 'xmlns:a="http://schemas.openxmlformats.org/drawingml/2006/main"'
def drawing(blip, descr="", link=""):
    return (f'<w:drawing><wp:inline><wp:extent cx="19050" cy="9525"/><wp:docPr id="1" name="Picture 1" descr="{descr}">{link}</wp:docPr>'
        f'<a:graphic {A}><a:graphicData uri="http://schemas.openxmlformats.org/drawingml/2006/picture"><pic:pic><pic:nvPicPr><pic:cNvPr id="0" name="red.png"/><pic:cNvPicPr/></pic:nvPicPr>'
        f'<pic:blipFill><a:blip {blip}/><a:stretch><a:fillRect/></a:stretch></pic:blipFill></pic:pic></a:graphicData></a:graphic></wp:inline></w:drawing>')
def vml(descr=""):
    return f'<w:pict><v:shape id="_x0000_i1025" style="width:1.5pt;height:.75pt" alt="{descr}"><v:imagedata r:id="rId1" o:title="red"/></v:shape></w:pict>'
pictures = "".join([
    p(r("Before ") + f'<w:r>{drawing('r:embed="rId1"', "Red &amp; &quot;blue&quot;")}</w:r>' + r(" after")),
    p(f'<w:r>{drawing('r:embed="rId1"', "linked", f'<a:hlinkClick {A} r:id="rId2" tooltip="tip"/>')}</w:r>'),
    p(f'<w:hyperlink r:id="rId2"><w:r>{drawing('r:embed="rId1"')}</w:r></w:hyperlink>'),
    p(f'<w:r><mc:AlternateContent><mc:Choice Requires="wps">{drawing('r:embed="rId1"', "once")}</mc:Choice><mc:Fallback>{vml("twice")}</mc:Fallback></mc:AlternateContent></w:r>'),
    p(f'<w:r>{vml("old")}</w:r>'),
    p(f'<w:r>{drawing('r:link="rId3"', "elsewhere")}</w:r>'),
    p(r("Missing: ") + f'<w:r>{drawing('r:embed="rId4"', "gone")}{drawing('r:embed="rId5"', "unknown")}</w:r>' + r("nothing")),
])
WP = W + ' xmlns:wp="http://schemas.openxmlformats.org/drawingml/2006/wordprocessingDrawing" xmlns:pic="http://schemas.openxmlformats.org/drawingml/2006/picture" xmlns:v="urn:schemas-microsoft-com:vml" xmlns:o="urn:schemas-microsoft-com:office:office"'
package(OUT + "docx-pictures.docx", {
    "[Content_Types].xml": '<Types xmlns="http://schemas.openxmlformats.org/package/2006/content-types"/>',
    "word/document.xml": f"<w:document {WP}><w:body>{pictures}<w:sectPr/></w:body></w:document>",
    "word/_rels/document.xml.rels": '<Relationships xmlns="http://schemas.openxmlformats.org/package/2006/relationships">'
        f'<Relationship Id="rId1" Type="{REL}/image" Target="media/image1.png"/>'
        f'<Relationship Id="rId2" Type="{REL}/hyperlink" Target="https://example.com/" TargetMode="External"/>'
        f'<Relationship Id="rId3" Type="{REL}/image" Target="https://example.com/red.png" TargetMode="External"/>'
        f'<Relationship Id="rId4" Type="{REL}/image" Target="media/image2.png"/></Relationships>',
    "word/media/image1.png": RED,
})
