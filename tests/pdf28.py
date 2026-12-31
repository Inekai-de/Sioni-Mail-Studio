"""Save attachments across messages and reuse a selection across mailbox and type filters."""
import io
import sqlite3
import sys
import tempfile
from email import policy
from email.message import EmailMessage
from email.parser import BytesParser
from pathlib import Path

from playwright.sync_api import expect
from reportlab.pdfgen import canvas
from studio_workflows import check


def scenario(main, window, request, windows, root):
    database = root / "mail.sqlite3"
    target = root / "Familie"
    target.mkdir()
    (target / "Plan.txt").write_bytes(b"schon vorhanden")
    collection = root / "Auswahl"
    collection.mkdir()
    with sqlite3.connect(database) as db:
        db.execute("INSERT OR REPLACE INTO settings VALUES('guard_attachments','false')")
    def run(cmd, args):
        response = request(cmd, args)
        assert "error" not in response, (cmd, response)
        return response["value"]

    pdf = io.BytesIO()
    document = canvas.Canvas(pdf)
    for text in ["Sommerfest am Mittwoch", "Sommerfest am Donnerstag"]:
        document.drawString(50,700,text)
        document.showPage()
    document.save()
    payloads = [("Brief-A", 1, [("Plan.txt","text","plain",b"Montag"),("Einladung.PDF","application","pdf",pdf.getvalue())]),
                ("Brief-B", 2, [("Plan.txt","text","plain",b"Dienstag"),("Beleg.pdf","application","pdf",pdf.getvalue()),("Defekt.pdf","application","pdf",b"bad")])]
    mids = []
    for subject, account, files in payloads:
        message = EmailMessage(policy=policy.SMTP)
        message["Subject"], message["From"] = subject, "school@example.test"
        message.set_content("Information zur Schule")
        for name,maintype,subtype,data in files:
            message.add_attachment(data,maintype=maintype,subtype=subtype,filename=name)
        name=root/(subject+".eml");name.write_bytes(message.as_bytes())
        run("import",{"path":str(name)})
        with sqlite3.connect(database) as db:
            mid = db.execute("UPDATE messages SET folder_id=?,account_id=?,unread=1,date='2020-01-01T12:00:00Z' WHERE subject=? RETURNING id",
                (10*account,account,subject)).fetchone()[0]
            mids.append(mid)

    main.set_default_timeout(30000)
    main.reload();main.wait_for_selector(".mailrow")
    main.evaluate('MailTools.bundle26('+str(mids[0])+' ,"pdf",'+str(mids)+')')
    d=main.locator("#dialog")
    print(d.inner_text())
    expect(d).to_contain_text("2 Seiten")
    expect(d).to_contain_text("Ausgelassen")
    expect(d).to_contain_text("Inhalt wie")
    d.locator("input[placeholder]").first.fill("9")
    d.locator(".submit").click()
    expect(d).to_contain_text("Seitenbereich")
    d.locator("input[placeholder]").first.fill("1")
    d.locator("input[placeholder]").last.fill("2")
    d.locator('[aria-label="Nach oben"]').last.click()
    d.locator(".submit").click()
    main.wait_for_timeout(500)
    print(windows[-1])
    preview=window("print",windows[-1]["seed"])
    preview.set_default_timeout(30000)
    preview.wait_for_selector(".print-frame")
    preview.wait_for_timeout(1500)
    print(preview.locator('body').inner_text()[:250])
    assert preview.evaluate('document.querySelector(".print-frame").contentDocument.querySelectorAll("img").length')==2
    txt=preview.evaluate('document.querySelector(".print-frame").contentDocument.body.innerText')
    assert "Information zur Schule" not in txt and txt.index("Beleg.pdf")<txt.index("Einladung.PDF"),txt
    print("PASS PDF28")
with tempfile.TemporaryDirectory() as tmp:check(sys.argv[1],sys.argv[2],Path(tmp),scenario)
