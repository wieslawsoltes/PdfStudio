"""Independent consumer checks for artifacts emitted by tests/export.rs.

Run: PDF_STUDIO_OFFICE_ARTIFACT_DIR=/tmp/pdfstudio-office cargo test -p pdf-studio-office
     python crates/pdf-studio-office/tests/validate_with_python.py /tmp/pdfstudio-office
Requires python-docx, openpyxl, python-pptx and lxml. This checks editable native
structures and package relationships; it does not claim a Microsoft Office render.
"""
from pathlib import Path
import argparse
import posixpath
from zipfile import ZipFile
from lxml import etree
from docx import Document
from openpyxl import load_workbook
from pptx import Presentation


def validate_packages(directory: Path) -> None:
    for extension in ("docx", "xlsx", "pptx"):
        with ZipFile(directory / f"editable.{extension}") as package:
            names = set(package.namelist())
            assert len(names) == len(package.namelist())
            for name in names:
                parser = etree.XMLParser(resolve_entities=False, no_network=True)
                root = etree.fromstring(package.read(name), parser=parser)
                assert not root.getroottree().docinfo.doctype
                if not name.endswith(".rels"):
                    continue
                base = "" if name == "_rels/.rels" else name.split("/_rels/")[0]
                ids = set()
                for rel in root:
                    assert rel.attrib["Id"] not in ids
                    ids.add(rel.attrib["Id"])
                    assert "TargetMode" not in rel.attrib
                    target = posixpath.normpath(posixpath.join(base, rel.attrib["Target"]))
                    assert target in names, (name, target)
    word = Document(directory / "editable.docx")
    assert [p.text for p in word.paragraphs if p.text] == ["Heading <&> café\n第二行", "Last page"]
    assert len(word.sections) == 2 and len(word.tables) == 1
    assert word.tables[0].cell(1, 1).text == "café & <xml>"
    assert word.paragraphs[0].runs[0].bold
    workbook = load_workbook(directory / "editable.xlsx", data_only=False)
    assert workbook.sheetnames == ["Page 1 Table 1"]
    assert workbook.active["A2"].value == '=HYPERLINK("https://example.test")'
    assert workbook.active["A2"].data_type == "s", "Source text became an executable formula"
    assert workbook.active["B2"].value == "café & <xml>"
    assert workbook.active["B2"].alignment.wrap_text
    presentation = Presentation(directory / "editable.pptx")
    assert len(presentation.slides) == 2
    assert len(presentation.slide_masters) == 1 and len(presentation.slide_layouts) == 1
    heading, table = presentation.slides[0].shapes
    assert heading.text == "Heading <&> café\n第二行"
    assert heading.text_frame.paragraphs[0].runs[0].font.bold
    assert table.has_table, "The table must be a native editable DrawingML table"
    assert table.table.cell(1, 1).text == "café & <xml>"
    last = presentation.slides[1].shapes[0]
    assert last.text == "Last page" and last.rotation == 345
    # Re-serialize with independent consumers and reopen, exercising the graph
    # and native models beyond merely accepting well-formed XML.
    word.save(directory / "consumer-roundtrip.docx")
    workbook.save(directory / "consumer-roundtrip.xlsx")
    presentation.save(directory / "consumer-roundtrip.pptx")
    assert Document(directory / "consumer-roundtrip.docx").tables[0].cell(1, 1).text == "café & <xml>"
    assert load_workbook(directory / "consumer-roundtrip.xlsx").active["A2"].data_type == "s"
    assert Presentation(directory / "consumer-roundtrip.pptx").slides[0].shapes[1].has_table
    print("Independent DOCX/XLSX/PPTX reader and editable-structure roundtrip checks passed.")


if __name__ == "__main__":
    parser = argparse.ArgumentParser()
    parser.add_argument("directory", type=Path)
    validate_packages(parser.parse_args().directory)
