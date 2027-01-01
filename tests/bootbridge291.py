import json
import mimetypes
import os
import sqlite3
import subprocess
import sys
import tempfile
from pathlib import Path
from urllib.parse import urlsplit

from playwright.sync_api import expect, sync_playwright
APP=Path(__file__).resolve().parents[1]
BRIDGE=["--exact","tests::ui_test_bridge","--ignored","--nocapture"]
PINK = "#da228a"
GREEN = "#69c679"
GOLD = "#e7b859"
PURPLE = "#9557e1"


def seed(path):
    with sqlite3.connect(path) as db:
        for key, value in {"demo_mode":False, "reading_pane_enabled":False,
                           "category_colors":{"Projekt":"#eb811c"}, "favorite_subject_color":False}.items():
            db.execute("INSERT OR REPLACE INTO settings(key,value) VALUES(?,?)",(key,json.dumps(value)))
        for i, protocol in ((1,"imap"),(2,"pop3")):
            db.execute("INSERT INTO accounts(id,email,protocol,enabled,mail_color) VALUES(?,?,?,0,'#1f72a2')",
                       (i,f"konto{i}@beispiel.example",protocol))
            db.execute("INSERT INTO folders(id,account_id,name,remote_name,kind) VALUES(?,?,'Eingang','INBOX','inbox')",(10*i,i))
        label = db.execute("INSERT INTO favorite_labels(name,color) VALUES('Rosengarten',?) RETURNING id",(PINK,)).fetchone()[0]
        db.execute("INSERT INTO favorite_labels(name,color) VALUES('Wald',?)",(GREEN,))
        db.execute("INSERT INTO sender_favorites(sender,label_id) VALUES('team@beispiel.example',?)",(label,))
        for i,(account,sender,cat,starred) in enumerate([
                (1,"team@beispiel.example","Projekt",0),(2,"Team <TEAM@beispiel.example>","",0),
                (1,"gold@beispiel.example","",1),(2,"neutral@beispiel.example","Projekt",0)],1):
            db.execute("""INSERT INTO messages(id,folder_id,account_id,sender,sender_name,subject,source_key,
                date,category,unread,starred) VALUES(?,?,?,?,?,?,?,datetime('now'),?,?,?)""",
                       (i,10*account,account,sender,"Absender",f"Nachricht {i}",f"test-{i}",cat,i%2,starred))





def check(program, browser_path, root, scenario=None, picker=None, locale=None):
    env={**os.environ,"SIONI_QA_PROFILE":str(root),"SIONI_QA_ONBOARDING":"1"}
    subprocess.run([program,*BRIDGE],env=env,input=b"",check=True,stdout=subprocess.DEVNULL)
    database=root/"mail.sqlite3"
    seed(database)
    with sqlite3.connect(database) as db:
        db.execute("UPDATE accounts SET enabled=0")
        db.execute("UPDATE settings SET value='true' WHERE key='reading_pane_enabled'")
        db.execute("UPDATE messages SET subject='Schulprojekt',sender='school@example.test',body_state='full',body_text='Sprechtag 30.11. oder 02.12.2026 um 15:30.' WHERE id=1")
        db.execute("INSERT INTO tasks(title) VALUES('Schulprojekt')")
        db.execute("INSERT INTO contacts(name,email) VALUES('Schulprojekt','school@example.test')")
        db.execute("INSERT OR REPLACE INTO settings VALUES('notes',?)",(json.dumps("Notizen\nSchulprojekt besprechen"),))
        db.execute("INSERT OR REPLACE INTO settings VALUES('sync_enabled','false')")
    (root/"updates").mkdir(exist_ok=True)
    (root/"updates"/"client.json").write_text(json.dumps({"github_v1":True,"installer":{"auto":True,"popup":True,"release":{"version":"9.0","build":1,"channel":"stable","notes":"Demo","sha256":"0"*64,"length":100}}}))
    with subprocess.Popen([program,*BRIDGE],env=env,stdin=subprocess.PIPE,stdout=subprocess.PIPE,text=True,encoding="utf-8") as backend:
        assert any("SIONI_READY" in line for line in backend.stdout)
        windows=[];calls=[];errors=[]
        offline_backup=False
        def request(cmd,args):
            calls.append(cmd)
            if cmd=="pick" and picker is not None: return {"value":picker(args)}
            if scenario and cmd=="dispatchMail":return {"value":None}
            if offline_backup and cmd=="automaticBackupStatus":
                return {"value":{"configured":True,"folder":"Archiv"}}
            if offline_backup and cmd=="automaticBackup" and args.get("force"):
                return {"error":"Der Sicherungsordner ist nicht erreichbar."}
            if cmd=="window":windows.append(args);return {"value":True}
            if cmd in {"notify","title","desktopView","desktopCheckpoint","appLockScreenReady","close"}:return {"value":True}
            backend.stdin.write(json.dumps({"cmd":cmd,"args":args})+"\n");backend.stdin.flush()
            for line in backend.stdout:
                if line.startswith("SIONI_REPLY "):return json.loads(line[12:])
            raise RuntimeError(cmd)
        def route(r):
            u=urlsplit(r.request.url)
            if u.netloc!="sioni.localhost":return r.abort()
            name=u.path.lstrip("/") or "index.html"
            target=APP/("assets" if name=="logo.png" else "ui")/name
            if not target.is_file():return r.abort()
            return r.fulfill(path=target,content_type=mimetypes.guess_type(name)[0] or "application/octet-stream")
        try:
            with sync_playwright() as pw:
                browser=pw.chromium.launch(executable_path=browser_path,args=["--no-zygote","--single-process","--lang=de"])
                ctx=browser.new_context(locale=locale,viewport={"width":1550,"height":900})
                ctx.expose_function("nativeRequest",request);ctx.route("**/*",route)
                def window(mode,settings):
                    page=ctx.new_page();page.set_default_timeout(6500)
                    page.on("pageerror",lambda e:errors.append(str(e)))
                    page.add_init_script("window.SIONI="+json.dumps({"mode":mode,"seed":settings})+
                        ";window.ipc={async postMessage(s){const m=JSON.parse(s);window.sioniResult([m.ticket,await nativeRequest(m.cmd,m.args||{})])}}")
                    page.goto("http://sioni.localhost/index.html")
                    return page
                main=window("main",{})
                expect(main.locator("#search")).to_be_visible()
                if scenario:
                    scenario(main,window,request,windows,root)
                    assert not errors,errors
                    browser.close()
                    return
        finally:backend.stdin.close();backend.wait(timeout=10)
