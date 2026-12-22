use workchat::{
    Answer, Contact, Content, DingTalk, DingTalkKeys, Error, Feishu, FeishuKeys, Login, Message,
    Office, Place, WeCom, WeComKeys, Why,
};

use crate::common::{answer, card, file, message};

fn offices() -> Vec<Box<dyn Office>> {
    let text = |t: &str| t.to_owned();
    vec![
        Box::new(
            WeCom::new(&WeComKeys {
                corp: text("c"),
                agent: 1,
                secret: text("s3cret"),
                ..WeComKeys::default()
            })
            .unwrap(),
        ),
        Box::new(
            DingTalk::new(&DingTalkKeys {
                app: text("a"),
                secret: text("s3cret"),
                agent: 1,
                ..DingTalkKeys::default()
            })
            .unwrap(),
        ),
        Box::new(
            Feishu::new(&FeishuKeys {
                app: text("a"),
                secret: text("s3cret"),
                ..FeishuKeys::default()
            })
            .unwrap(),
        ),
    ]
}

#[test]
fn bad_messages_are_found_before_anything_is_sent() {
    let bad = |field: &'static str, change: &dyn Fn(&mut Message)| {
        for office in offices() {
            let mut one = message(&["ada"], Content::Card(card()));
            change(&mut one);
            let error = office.send("T1", &one).unwrap_err();
            assert_eq!(error, Error::BadField(field));
        }
    };
    bad("number", &|m| m.number.clear());
    bad("number", &|m| m.number = "a b".to_owned());
    bad("to", &|m| m.to.clear());
    bad("to", &|m| m.to = vec!["a|b".to_owned()]);
    bad("to", &|m| m.to = vec!["a".to_owned(); 10_001]);
    // Everybody.
    bad("to", &|m| m.to = vec!["ada".to_owned(), "@all".to_owned()]);
    bad("text", &|m| m.what = Content::Text(" ".to_owned()));
    bad("text", &|m| m.what = Content::Text("a".repeat(200_000)));
    let change = |m: &mut Message, link: &str| {
        let mut card = card();
        card.link = link.to_owned();
        m.what = Content::Card(card);
    };
    for link in [
        "",
        "javascript:alert(1)",
        "https://",
        "https://a b",
        "/orders/1",
    ] {
        bad("link", &|m| change(m, link));
    }
    bad("title", &|m| {
        let mut card = card();
        card.title.clear();
        m.what = Content::Card(card);
    });
    for name in ["", "a\"b.pdf", "a\r\nb.pdf", "../a.pdf"] {
        bad("file", &|m| m.what = Content::File(file(name)));
    }
    bad("file", &|m| {
        let mut file = file("a.pdf");
        file.bytes.clear();
        m.what = Content::File(file);
    });
    for office in offices() {
        let one = message(&["ada"], Content::Card(card()));
        let error = office.send("a b", &one).unwrap_err();
        assert_eq!(error, Error::BadField("token"));
    }
}

#[test]
fn bad_logins_are_found() {
    for office in offices() {
        let page = |back: &str, state: &str| {
            let page = office.login_page(back, state, Place::Browser);
            page.unwrap_err()
        };
        assert_eq!(page("ftp://a/b", "S"), Error::BadField("back"));
        assert_eq!(page("https://a/b", ""), Error::BadField("state"));
        assert_eq!(page("https://a/b", "a&b"), Error::BadField("state"));
        let login = Login::default();
        assert_eq!(
            office.who("T1", &login).unwrap_err(),
            Error::BadField("code")
        );
    }
}

#[test]
fn nothing_shows_a_secret_when_printed() {
    for office in offices() {
        let talk = office.token().unwrap();
        assert!(!format!("{talk:?}").contains("s3cret"));
        let mail = office.send("T0KEN", &message(&["ada"], Content::Text("a".to_owned())));
        let mail = mail.unwrap();
        let headers = format!("{:?}", mail.request().headers());
        assert!(!headers.contains("T0KEN"), "{headers}");
        let back = "/back?code=C0DE&authCode=C0DE&state=S1".parse().unwrap();
        let back = office.came_back(&back).unwrap();
        assert!(!format!("{back:?}").contains("C0DE") && format!("{back:?}").contains("S1"));
    }
    let login = Login {
        code: "C0DE".to_owned(),
        ..Login::default()
    };
    assert!(!format!("{login:?}").contains("C0DE"));
}

#[test]
fn an_office_in_trouble_says_so_itself() {
    for office in offices() {
        let hear = |status, body| office.token().unwrap().hear(&answer(status, body));
        let Answer::Unknown(said) = hear(500, r#"{"code":2200,"msg":"Internal Error"}"#) else {
            panic!()
        };
        assert_eq!(
            (said.code.as_str(), said.text.as_str()),
            ("2200", "Internal Error")
        );
        let Answer::Unknown(said) = hear(502, "<html>") else {
            panic!()
        };
        assert_eq!(said.code, "502");
        // It will not be smaller the next time.
        assert!(matches!(
            hear(413, "<html>"),
            Answer::Refused(Why::Wrong, _)
        ));
    }
}

#[test]
fn phones_and_mail_addresses_are_sent_as_the_offices_take_them() {
    for office in offices() {
        let find = |by: Contact| office.find("T1", &by);
        let phone = |text: &str| find(Contact::Phone(text.to_owned()));
        let asked = phone("+86 138-0013 8000").unwrap();
        let body = String::from_utf8_lossy(asked.request().body()).into_owned();
        assert!(
            body.contains("13800138000") && !body.contains("86"),
            "{body}"
        );
        for bad in ["", "+86", "12a45678", "+49 +151123456"] {
            assert_eq!(phone(bad).unwrap_err(), Error::BadField("phone"));
        }
        for bad in ["a@b.c\n", "ada", "@b.c", "a@b@c", "a b@c.d"] {
            let error = find(Contact::Email(bad.to_owned())).unwrap_err();
            let own = matches!(error, Error::BadField("email") | Error::NotOffered("email"));
            assert!(own, "{bad:?} {error}");
        }
    }
}

/// Whatever they say, nothing breaks.
#[test]
fn odd_answers_break_nothing() {
    let odd = [
        (200, ""),
        (200, "[]"),
        (200, "null"),
        (200, "{}"),
        (200, r#"{"errcode":0,"code":0}"#),
        (200, r#"{"errcode":"x","code":[]}"#),
        (
            200,
            r#"{"errcode":0,"code":0,"result":5,"data":[],"userid":{}}"#,
        ),
        (302, ""),
        (404, "<html>"),
        (500, r#"{"errcode":0,"code":0}"#),
    ];
    for office in offices() {
        for (status, body) in odd {
            let answer = answer(status, body);
            let login = Login {
                code: "C".to_owned(),
                ..Login::default()
            };
            let phone = Contact::Phone("+8613800138000".to_owned());
            let _ = office.token().unwrap().hear(&answer);
            let _ = office.who("T", &login).unwrap().hear(&answer);
            let _ = office.company("T", 10).unwrap().hear(&answer);
            let _ = office.person("T", "a").unwrap().hear(&answer);
            let _ = office.find("T", &phone).unwrap().hear(&answer);
            let one = message(&["ada"], Content::File(file("a.pdf")));
            let out = office.send("T", &one).unwrap().hear(&answer);
            assert!(!matches!(out, workchat::Answer::Done(_)), "{status} {body}");
        }
    }
}
