use super::*;
use crate::{mime, store::Store};

#[test]
fn brand_signal_requires_a_known_sender_name_and_checks_domain_boundaries() {
    let check =
        |name: &str, sender: &str| header_flags(&json!({"sender":sender,"sender_name":name}));
    assert_eq!(
        check("STRATO GmbH Kundenservice", "support@briefe.strato.de"),
        0
    );
    assert_eq!(check("STRATO", "service@STRATO.DE."), 0);
    assert_eq!(check("Stratos Verein", "info@example.test"), 0);
    assert_eq!(
        check("Team STRATO", "info@strato.de.example.test"),
        BRAND_MISMATCH
    );
    assert_eq!(
        check("Strato GmbH Kundenservice", "buchhaltung@bau.example"),
        BRAND_MISMATCH
    );
    assert_eq!(check("Paypal", "support@notpaypal.com"), BRAND_MISMATCH);
    assert_eq!(check("Ａｐｐｌｅ", "news@example.test"), BRAND_MISMATCH);
    let hidden = check("Stra\u{200b}to Kundenservice", "service@bau.example");
    assert_ne!(hidden & INVISIBLE, 0);
    assert_ne!(hidden & BRAND_MISMATCH, 0);
    assert!(!deceptive(hidden));
}

#[test]
fn script_signals_apply_inside_tokens_not_multilingual_sentences() {
    assert_eq!(
        text_flags("Überweisung • Привет мир! Πρόγραμμα 🧑‍🍳  Français und Σωκράτης"),
        0
    );
    assert_eq!(text_flags("\u{200c} \u{200b} \u{200c}\u{200b} "), 0);
    assert_eq!(text_flags("Оnline"), MIXED);
    assert_eq!(text_flags("Micrοsoft"), MIXED);
    assert_ne!(text_flags("Pay\u{ad}Pal") & INVISIBLE, 0);
    assert_ne!(content_flags("<b>Pa</b>&#x200b;yPal") & INVISIBLE, 0);
    assert_eq!(content_flags("<div>Hallo</div><div>Привет</div>"), 0);
    assert_ne!(content_flags("<p>Pay<strong>Р</strong>al</p>") & MIXED, 0);
    assert_ne!(
        content_flags("<a href='https://exam&#x200b;ple.test'>Open</a>") & INVISIBLE,
        0
    );
    assert_ne!(
        content_flags("<a href='https://example.test/a%E2%80%8Bb'>Open</a>") & INVISIBLE,
        0
    );
    assert_ne!(
        header_flags(&json!({"subject":"Zah\u{202e}lung"})) & INVISIBLE,
        0
    );
    assert!(inspect_summary(&json!({"body_text":"Zahl\u{200b}ung"}))["warn"] == true);
}

#[test]
fn compare_printed_address_to_decoded_url_offline() -> Result<()> {
    let url =
        "https://eur02.safelinks.protection.outlook.com/?url=https%3A%2F%2Fziel.test%2Fpost&data=x";
    let good = format!("<a href='{url}'>https://www.ziel.test/post</a>");
    let bad = format!("<a href='{url}'><strong>https://konto.test</strong></a>");
    assert_eq!(content_flags(&good), 0);
    assert_ne!(
        content_flags("<a href='https://ziel.test/trick'>https://ziel.test/mail</a>")
            & LINK_MISMATCH,
        0
    );
    assert_ne!(
        content_flags("<a href='https://ziel.test'>Zur Anmeldung: https://konto.test</a>")
            & LINK_MISMATCH,
        0
    );
    assert_ne!(
        content_flags("<a href='https://ziel.test'><img alt='https://konto.test'></a>")
            & LINK_MISMATCH,
        0
    );
    assert_eq!(content_flags(&format!("<a href='{url}'>{url}</a>")), 0);
    assert_ne!(content_flags(&bad) & LINK_MISMATCH, 0);
    assert_ne!(
        content_flags("<a href='https://ziel.test:8080'>https://ziel.test</a>") & LINK_MISMATCH,
        0
    );
    let result = inspect_links(&json!({"links":[{"url":url,"label":"https://konto.test"}]}))?;
    assert_eq!(result[0]["destinations"], json!(["https://ziel.test/post"]));
    assert_eq!(result[0]["reasons"], json!(reasons(LINK_MISMATCH)));
    assert!(inspect_links(&json!({"links":vec![json!({});257]})).is_err());
    Ok(())
}

#[test]
fn pass_report_does_not_silence_warning_or_move_the_mail() -> Result<()> {
    let temp = tempfile::tempdir()?;
    let store = Store::open(temp.path())?;
    let db = store.db()?;
    db.execute("INSERT INTO accounts(id,name,email,imap_host,imap_security) VALUES(1,'Test','abc@example.test','imap.gmail.com','ssl')",[])?;
    let folder = store::folder(&db, Some(1), "Posteingang", "inbox", Some("INBOX"))?;
    db.execute("INSERT INTO messages(account_id,folder_id,sender,sender_name,source_key,body_state,unread) VALUES(1,?,'post@bau.example','Strato GmbH Kundenservice','example','headers',1)",[folder])?;
    let id = db.last_insert_rowid();
    let raw=b"From: Strato GmbH Kundenservice <post@bau.example>\r\nAuthentication-Results: mx.google.com; dkim=pass header.d=bau.example; dmarc=pass header.from=bau.example\r\nReceived: from edge.example.test by mx.google.com with ESMTPS; Sat, 19 Dec 2026 10:00:00 +0000\r\nSubject: Konto\r\nX-Spam-Flag: NO\r\n\r\nTest";
    let h = mime::headers(raw)?;
    assert!(!register_header(&db, id, &h, 0)?);
    mime::store_raw(&store, &db, raw, folder, Some(1), Some(id), None)?;
    for legacy in [false, true] {
        if legacy {
            db.execute(
                "UPDATE mail_screening SET flags=0,complete=1 WHERE message=?",
                [id],
            )?;
        }
        let m = mime::details(&store, &db, id)?;
        assert_eq!(m["folder_kind"], "inbox");
        assert_eq!(m["screening"]["provider_auth"], "pass");
        assert_eq!(m["screening"]["warn"], true);
        assert_eq!(m["screening"]["flags"], BRAND_MISMATCH);
        assert_eq!(m["auto_images"], false);
        assert_eq!(
            link(
                &db,
                &json!({"id":id,"url":"https://example.test","label":"Mehr"}),
                false
            )?["ask"],
            true
        );
        assert!(
            db.query_row("SELECT unread FROM messages WHERE id=?", [id], |r| r
                .get::<_, bool>(0))?
        );
    }
    Ok(())
}
