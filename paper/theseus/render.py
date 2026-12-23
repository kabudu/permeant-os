"""Render the six-section report with ReportLab; run from the repository root."""
from pathlib import Path
import re
from reportlab.lib.colors import HexColor
from reportlab.lib.styles import ParagraphStyle
from reportlab.pdfgen.canvas import Canvas
from reportlab.platypus import Paragraph, Table

source = Path(__file__).with_name("theseus.md")
out = Path("output/pdf/project-theseus.pdf")
out.parent.mkdir(parents=True, exist_ok=True)
c = Canvas(str(out), pagesize=(612, 792), invariant=True)
c.setTitle("Theseus: Towards model-independent identity and continuity in AI agents")
ink, teal, pale = "#132944", "#006E72", "#E5F4F3"
pages = source.read_text().strip().split("\n\n---\n\n")
for number, page in enumerate(pages, 1):
    c.setFillColor(HexColor(teal))
    c.rect(48, 749, 16, 4, fill=1, stroke=0)
    c.setFont("Helvetica-Bold", 9)
    c.drawString(74, 748, "PermeantOS    /    RESEARCH                                    PROJECT THESEUS")
    c.drawRightString(564, 748, "ACB-0    /    PILOT")
    y = 727
    for block in page.split("\n\n"):
        size, leading, face, colour = 12, 17, "Times-Roman", ink
        if block.startswith("# "):
            size, leading, face, block = 24, 27, "Helvetica-Bold", block[2:]
        elif block.startswith("## "):
            size, leading, face, colour, block = 15, 18, "Helvetica-Bold", teal, block[3:]
            y -= 4
        elif block.startswith("["):
            size, leading = 10, 13
        if block.startswith("|"):
            rows = [[v.strip() for v in line.strip("|").split("|")] for line in block.splitlines()]
            obj = Table(rows, colWidths=[136,76,76,76,76,76],rowHeights=20,style=[
                ("BACKGROUND",(0,0),(-1,0),HexColor(ink)),
                ("ROWBACKGROUNDS",(0,1),(-1,-1),[HexColor(pale),HexColor("#FFFFFF")]),
                ("TEXTCOLOR",(0,0),(-1,0),HexColor("#FFFFFF")),
                ("FONTNAME",(0,0),(-1,0),"Helvetica-Bold"),
                ("ALIGN",(1,0),(-1,-1),"CENTER")])
        else:
            body = re.sub(r'https://[^ ]+',lambda m: f'<a href="{m[0]}" color="{teal}">{m[0]}</a>',block)
            obj = Paragraph(body, ParagraphStyle("body",fontName=face,fontSize=size,
                leading=leading,textColor=HexColor(colour)))
        _, h = obj.wrap(516, 720)
        y -= h
        obj.drawOn(c, 48, y)
        y -= 9
    print(number, y)
    if y < 42:
        raise ValueError("Report section is too long")
    c.setFont("Helvetica", 9)
    c.setFillColor(HexColor(ink))
    c.drawString(48, 32, "PermeantOS    /    Technical report 01                                         23 December 2026")
    c.drawRightString(564, 32, f"{number:02}    /    {len(pages):02}")
    c.showPage()
c.save()
