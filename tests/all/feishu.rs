use aws_lc_rs::digest::{SHA256, digest};
use http::Request;
use serde_json::{Value, json};
use workchat::{
    Answer, Back, Contact, Content, Error, Feishu, FeishuKeys, Ids, Login, Office, Place, Standing,
    What, Why,
};

use crate::common::{answer, call, card, done, file, message, play};

fn keys() -> FeishuKeys {
    FeishuKeys {
        app: "cli_1".to_owned(),
        secret: "secret".to_owned(),
        ids: Ids::Open,
        push_token: "word".to_owned(),
        push_key: "test key".to_owned(),
    }
}

fn feishu() -> Feishu {
    Feishu::new(&keys()).unwrap()
}

#[test]
fn the_token_comes() {
    let (sent, token) = done(
        feishu().token().unwrap(),
        &[r#"{"code":0,"access_token":"T1","expires_in":7200,"token_type":"Bearer"}"#],
    );
    assert_eq!(sent[0].uri, "https://accounts.feishu.cn/oauth/v3/token");
    assert_eq!(
        sent[0].body,
        "grant_type=client_credentials&client_id=cli_1&client_secret=secret"
    );
    assert_eq!((token.text.as_str(), token.seconds), ("T1", 7200));
}

#[test]
fn somebody_logs_in() {
    let feishu = feishu();
    let page = feishu.login_page("https://example.com/in", "S1", Place::Inside);
    assert_eq!(
        page.unwrap(),
        "https://accounts.feishu.cn/open-apis/authen/v1/authorize?client_id=cli_1&response_type=code&redirect_uri=https%3A%2F%2Fexample.com%2Fin&state=S1"
    );
    let no = "/in?error=access_denied&state=S1".parse().unwrap();
    assert!(matches!(feishu.came_back(&no), Ok(Back::Denied { .. })));
    let login = Login {
        code: "C1".to_owned(),
        back: "https://example.com/in".to_owned(),
        place: Place::Browser,
    };
    let who = || feishu.who("T1", &login).unwrap();
    let theirs = r#"{"code":0,"access_token":"U1","expires_in":7200}"#;
    let (sent, ada) = done(
        who(),
        &[
            theirs,
            r#"{"code":0,"msg":"success","data":{"name":"Ada","avatar_url":"https://a/b","open_id":"ou_1","union_id":"on_1","mobile":"+8613800138000","employee_no":"7"}}"#,
        ],
    );
    assert!(
        sent[0]
            .body
            .contains("&code=C1&redirect_uri=https%3A%2F%2F")
    );
    assert_eq!(
        sent[1].uri,
        "https://open.feishu.cn/open-apis/authen/v1/user_info"
    );
    assert_eq!(sent[1].bearer, "Bearer U1");
    assert_eq!(
        (ada.id.as_str(), ada.number.as_deref()),
        ("ou_1", Some("7"))
    );
    assert_eq!(ada.standing, Standing::Active);
    let (_, old) = play(
        who(),
        &[r#"{"code":20003,"error":"invalid_grant","error_description":"used"}"#],
    );
    assert!(matches!(old, Answer::Refused(Why::Code, said) if said.text == "used"));
    let (_, not) = play(who(), &[r#"{"code":20010,"error_description":"no right"}"#]);
    assert!(matches!(not, Answer::Refused(Why::Outside, _)));

    // By `user_id`, but without the right to see it.
    let mut keys = keys();
    keys.ids = Ids::User;
    let other = Feishu::new(&keys).unwrap();
    let (_, none) = play(
        other.who("T1", &login).unwrap(),
        &[
            theirs,
            r#"{"code":0,"data":{"name":"Ada","open_id":"ou_1"}}"#,
        ],
    );
    assert!(matches!(none, Answer::Refused(Why::Rights, said) if said.code == "no_id"));
}

#[test]
fn the_company_is_read() {
    let (sent, company) = done(
        feishu().company("T1", 100).unwrap(),
        &[
            r#"{"code":0,"data":{"has_more":true,"page_token":"p2","items":[{"name":"Sales","open_department_id":"od_1","parent_department_id":"0","leader_user_id":"ou_1"}]}}"#,
            r#"{"code":0,"data":{"has_more":false,"items":[{"name":"North","open_department_id":"od_2","parent_department_id":"od_1"},{"name":"Old","open_department_id":"od_3","status":{"is_deleted":true}}]}}"#,
            r#"{"code":0,"data":{"has_more":false}}"#,
            r#"{"code":0,"data":{"has_more":false,"items":[{"open_id":"ou_1","name":"Ada","department_ids":["od_1"],"mobile":"+4915112345678","job_title":"Head","status":{"is_activated":true,"is_frozen":false,"is_resigned":false}},{"open_id":"ou_2","name":"Bob","status":{"is_activated":true,"is_frozen":true}}]}}"#,
            r#"{"code":0,"data":{"has_more":false,"items":[{"open_id":"ou_3","name":"Eve","status":{"is_activated":false,"is_unjoin":true}}]}}"#,
        ],
    );
    assert!(
        sent[0]
            .uri
            .contains("/departments/0/children?user_id_type=open_id&")
    );
    assert!(sent[1].uri.ends_with("&page_token=p2"));
    assert_eq!(sent[2].bearer, "Bearer T1");
    assert!(sent[3].uri.contains("department_id=od_1"));
    let ids: Vec<_> = company.departments.iter().map(|d| d.id.as_str()).collect();
    assert_eq!(ids, ["od_1", "od_2"]);
    assert_eq!(company.departments[0].leads, ["ou_1"]);
    let standing: Vec<_> = company.people.iter().map(|p| p.standing).collect();
    assert_eq!(
        standing,
        [Standing::Active, Standing::Stopped, Standing::Waiting]
    );
}

#[test]
fn a_card_is_sent_changed_seen_and_taken_back() {
    let feishu = feishu();
    let to = message(&["ou_1", "ou_2", "ou_3"], Content::Card(card()));
    let gone = r#"{"code":230013,"msg":"Bot has NO availability to this user."}"#;
    let (sent, out) = done(
        feishu.send("T1", &to).unwrap(),
        &[
            r#"{"code":0,"data":{"message_id":"om_1"}}"#,
            gone,
            r#"{"code":0,"data":{"message_id":"om_3"}}"#,
        ],
    );
    let first = sent[0].json();
    assert_eq!(first["receive_id"], "ou_1");
    // The same message to the same person is known by them again.
    let once: Vec<_> = sent.iter().map(|s| s.json()["uuid"].clone()).collect();
    assert!(once[0] != once[1] && once[0].as_str().unwrap().len() == 32);
    let again = feishu.send("T1", &to).unwrap();
    let again: Value = serde_json::from_slice(again.request().body()).unwrap();
    assert_eq!(again["uuid"], once[0]);
    let drawn: Value = serde_json::from_str(first["content"].as_str().unwrap()).unwrap();
    assert_eq!(drawn["header"]["text_tag_list"][0]["color"], "orange");
    assert_eq!(drawn["config"]["update_multi"], true);
    assert_eq!(out.ids, ["om_1", "om_3"]);
    let missed = &out.missed[0];
    assert_eq!((missed.id.as_str(), missed.why), ("ou_2", Why::NotFound));
    assert_eq!(missed.said.code, "230013");

    let fine = r#"{"code":0,"data":{}}"#;
    let (sent, none) = done(
        feishu.change("T1", &out.ids, &card()).unwrap(),
        &[fine, fine],
    );
    assert_eq!(none, []);
    assert_eq!(sent[1].how, "PATCH");
    assert!(sent[1].uri.ends_with("/im/v1/messages/om_3"));
    let (sent, seen) = done(
        feishu.seen("T1", &out.ids).unwrap(),
        &[
            r#"{"code":0,"data":{"has_more":true,"page_token":"p2","items":[{"user_id":"ou_1","timestamp":"1"}]}}"#,
            r#"{"code":0,"data":{"has_more":false,"items":[]}}"#,
            r#"{"code":0,"data":{"has_more":false,"items":[{"user_id":"ou_3","timestamp":"1"}]}}"#,
        ],
    );
    assert!(sent[1].uri.contains("om_1/read_users") && sent[1].uri.ends_with("page_token=p2"));
    let people: Vec<_> = seen.people.iter().map(|s| s.person.as_str()).collect();
    assert_eq!(people, ["ou_1", "ou_3"]);
    let (sent, none) = done(
        feishu.take_back("T1", &out.ids).unwrap(),
        &[r#"{"code":230011,"msg":"The message is recalled."}"#, fine],
    );
    assert_eq!(none, []);
    assert_eq!(sent[0].how, "DELETE");
    let bad = feishu.take_back("T1", &["om_1?x=../a".to_owned()]);
    assert_eq!(bad.unwrap_err(), Error::BadField("ids"));
}

#[test]
fn text_calls_nobody_and_files_go_first() {
    for call in [
        "<at user_id=\"all\">",
        "<AT user_id=\"all\">",
        "< at user_id=\"all\">",
    ] {
        let one = message(&["ou_1"], Content::Text(format!("a < b {call}x</at>")));
        let talk = feishu().send("T1", &one).unwrap();
        let body = String::from_utf8_lossy(talk.request().body()).to_lowercase();
        assert!(
            body.contains("a < b <\u{200b}") && !body.contains("<at"),
            "{body}"
        );
    }
    let feishu = feishu();
    let text = Content::Text("<at user_id=\"all\"></at> hi".to_owned());
    let talk = feishu.send("T1", &message(&["ou_1"], text)).unwrap();
    let body: Value = serde_json::from_slice(talk.request().body()).unwrap();
    assert!(!body["content"].as_str().unwrap().contains("<at"));
    let send = |what| feishu.send("T1", &message(&["ou_1"], what)).unwrap();
    let id = r#"{"code":0,"data":{"message_id":"om_1"}}"#;
    let (sent, _) = done(
        send(Content::File(file("a.PDF"))),
        &[r#"{"code":0,"data":{"file_key":"F1"}}"#, id],
    );
    assert!(sent[0].body.contains("name=\"file_type\"\r\n\r\npdf\r\n"));
    assert_eq!(sent[1].json()["content"], r#"{"file_key":"F1"}"#);
    let (sent, _) = done(
        send(Content::Picture(file("a.png"))),
        &[r#"{"code":0,"data":{"image_key":"I1"}}"#, id],
    );
    assert!(sent[0].uri.ends_with("/im/v1/images"));
    assert_eq!(sent[1].json()["msg_type"], "image");
}

#[test]
fn somebody_is_found() {
    let feishu = feishu();
    let phone = Contact::Phone("+4915112345678".to_owned());
    let (sent, found) = done(
        feishu.find("T1", &phone).unwrap(),
        &[r#"{"code":0,"data":{"user_list":[{"mobile":"+4915112345678","user_id":"ou_1"}]}}"#],
    );
    assert_eq!(sent[0].json(), json!({"mobiles": ["+4915112345678"]}));
    assert_eq!(found.as_deref(), Some("ou_1"));
    let mail = Contact::Email("a@b.example".to_owned());
    let (_, none) = done(
        feishu.find("T1", &mail).unwrap(),
        &[r#"{"code":0,"data":{"user_list":[{"email":"a@b.example"}]}}"#],
    );
    assert_eq!(none, None);
    let (_, none) = done(
        feishu.person("T1", "ou_9").unwrap(),
        &[r#"{"code":41050,"msg":"no user authority error"}"#],
    );
    assert_eq!(none, None);
    let (sent, ada) = done(
        feishu.person("T1", "ou_1").unwrap(),
        &[
            r#"{"code":0,"data":{"user":{"open_id":"ou_1","name":"Ada","department_ids":["0"],"status":{"is_activated":true}}}}"#,
        ],
    );
    assert!(
        sent[0]
            .uri
            .contains("/contact/v3/users/ou_1?user_id_type=open_id&")
    );
    assert!(ada.unwrap().departments.is_empty());
    let (_, limit) = play(
        feishu.person("T1", "ou_1").unwrap(),
        &[r#"{"code":99991400,"msg":"request trigger frequency limit"}"#],
    );
    assert!(matches!(limit, Answer::Refused(Why::Often, _)));
}

/// Closes something as `Feishu` does.
fn closed(event: &Value) -> String {
    use aws_lc_rs::cipher::{AES_256, EncryptingKey, EncryptionContext, UnboundCipherKey};
    use base64::Engine;
    let key = digest(&SHA256, b"test key");
    let mut plain = event.to_string().into_bytes();
    let fill = 16 - plain.len() % 16;
    plain.resize(plain.len() + fill, u8::try_from(fill).unwrap());
    let start = [7; 16];
    EncryptingKey::cbc(UnboundCipherKey::new(&AES_256, key.as_ref()).unwrap())
        .unwrap()
        .less_safe_encrypt(&mut plain, EncryptionContext::Iv128(start.into()))
        .unwrap();
    let all = [&start[..], &plain].concat();
    let secret = base64::engine::general_purpose::STANDARD.encode(all);
    json!({ "encrypt": secret }).to_string()
}

fn signed(body: &str) -> Request<Vec<u8>> {
    let hashed = digest(&SHA256, format!("1700000000n1test key{body}").as_bytes());
    let signature: String = hashed.as_ref().iter().map(|b| format!("{b:02x}")).collect();
    Request::post("https://example.com/push")
        .header("X-Lark-Request-Timestamp", "1700000000")
        .header("X-Lark-Request-Nonce", "n1")
        .header("X-Lark-Signature", signature)
        .body(body.as_bytes().to_vec())
        .unwrap()
}

fn event(kind: &str, event: &Value) -> Value {
    json!({
        "schema": "2.0",
        "header": {"event_id": "e1", "token": "word", "create_time": "1608725989000", "event_type": kind, "app_id": "cli_1"},
        "event": event,
    })
}

#[test]
fn events_are_read() {
    let feishu = feishu();
    let read = |value: &Value| feishu.events(&signed(&closed(value)), &call());
    let what = |kind: &str, more: &Value| {
        let mut out = read(&event(kind, more)).unwrap();
        assert_eq!(out.reply.status(), 200);
        let one = out.events.remove(0);
        assert_eq!(one.id, "e1");
        assert_eq!(one.at.unwrap().as_second(), 1_608_725_989);
        one.what
    };
    let ada = || "ou_1".to_owned();
    let person = json!({"object": {"open_id": "ou_1", "name": "Ada"}});
    assert_eq!(
        what("contact.user.updated_v3", &person),
        What::Person(ada())
    );
    assert_eq!(
        what("contact.user.deleted_v3", &person),
        What::PersonGone(ada())
    );
    let none = json!({"object": {"name": "Ada"}});
    let other = What::Other("contact.user.updated_v3".to_owned());
    assert_eq!(what("contact.user.updated_v3", &none), other);
    assert_eq!(
        what("contact.scope.updated_v3", &json!({})),
        What::Departments
    );
    let seen = json!({"reader": {"reader_id": {"open_id": "ou_1"}}, "message_id_list": ["om_1"]});
    assert_eq!(
        what("im.message.message_read_v1", &seen),
        What::Read {
            person: ada(),
            ids: vec!["om_1".to_owned()]
        }
    );
    let wrote = json!({"sender": {"sender_id": {"open_id": "ou_1"}}, "message": {"message_type": "text", "content": "{\"text\":\"hi\"}"}});
    assert_eq!(
        what("im.message.receive_v1", &wrote),
        What::Wrote {
            person: ada(),
            text: "hi".to_owned(),
            kind: "text".to_owned(),
            group: false
        }
    );
    // Words with a picture between them.
    let post = r#"{"title":"Order 17","content":[[{"tag":"text","text":"Please "},{"tag":"at","user_name":"Bob"}],[{"tag":"img","image_key":"i"}],[{"tag":"a","text":"look","href":"https://a"}]]}"#;
    let wrote = json!({"sender": {"sender_id": {"open_id": "ou_1"}}, "message": {"chat_type": "group", "message_type": "post", "content": post}});
    assert_eq!(
        what("im.message.receive_v1", &wrote),
        What::Wrote {
            person: ada(),
            text: "Order 17\nPlease Bob\n\nlook".to_owned(),
            kind: "post".to_owned(),
            group: true
        }
    );

    let mut foreign = event("a", &json!({}));
    foreign["header"]["app_id"] = json!("cli_2");
    assert_eq!(read(&foreign).unwrap_err(), Error::NotOurs);
    foreign["header"]["token"] = json!("other");
    assert_eq!(read(&foreign).unwrap_err(), Error::BadSignature);
    let body = closed(&event("a", &json!({})));
    let mut changed = signed(&body);
    changed.body_mut().push(b' ');
    let error = feishu.events(&changed, &call()).unwrap_err();
    assert_eq!(error, Error::BadSignature);
    // Without a signature only the question for the address is answered.
    let bare = |value: &Value| {
        let body = closed(value).into_bytes();
        let request = Request::post("/push").body(body).unwrap();
        feishu.events(&request, &call())
    };
    let error = bare(&event("a", &json!({}))).unwrap_err();
    assert_eq!(error, Error::BadSignature);
    let question = json!({"type": "url_verification", "token": "word", "challenge": "c1"});
    let out = bare(&question).unwrap();
    assert_eq!(out.reply.body(), br#"{"challenge":"c1"}"#);
    assert!(out.events.is_empty());
    let strange = json!({"type": "url_verification", "token": "x", "challenge": "c1"});
    assert_eq!(bare(&strange).unwrap_err(), Error::BadSignature);
}

#[test]
fn another_text_is_another_message() {
    let feishu = feishu();
    let mark = |number: &str, what: Content| {
        let mut one = message(&["ou_1"], what);
        one.number = number.to_owned();
        let mut talk = feishu.send("T1", &one).unwrap();
        if matches!(one.what, Content::File(_)) {
            // Each time it is uploaded it gets another name.
            let there = format!(r#"{{"code":0,"data":{{"file_key":"{}"}}}}"#, uuid_like());
            assert!(matches!(talk.hear(&answer(200, &there)), Answer::More));
        }
        let body: Value = serde_json::from_slice(talk.request().body()).unwrap();
        body["uuid"].as_str().unwrap().to_owned()
    };
    let text = |words: &str| Content::Text(words.to_owned());
    let first = mark("O-17", text("Order 17 waits"));
    assert_eq!(first, mark("O-17", text("Order 17 waits")));
    assert_ne!(first, mark("O-17", text("Order 17 was refused")));
    assert_ne!(first, mark("O-18", text("Order 17 waits")));
    let one = mark("O-17", Content::File(file("a.pdf")));
    assert_eq!(one, mark("O-17", Content::File(file("a.pdf"))));
    assert_ne!(one, mark("O-17", Content::File(file("b.pdf"))));
    // Another version of this library, or `preserve_order` of `serde_json` turned on, makes no other message of it.
    assert_eq!(
        mark("O-17", Content::Card(card())),
        "fec36fa4aa26d48ad0898e7bda6837c5"
    );
    assert_eq!(first, "712a8e86f7ea1d8228f8a40683d3d8d3");
}

/// Something else each time.
fn uuid_like() -> String {
    use std::sync::atomic::{AtomicUsize, Ordering};
    static NEXT: AtomicUsize = AtomicUsize::new(0);
    format!("file_{}", NEXT.fetch_add(1, Ordering::Relaxed))
}

#[test]
fn nobody_is_lost_when_pages_are_odd() {
    let company = || feishu().company("T1", 100).unwrap();
    let ada = r#"{"open_id":"ou_1","name":"Ada"}"#;
    let last = format!(r#"{{"code":0,"data":{{"has_more":false,"items":[{ada}]}}}}"#);
    // A page may bring nobody, and the next one somebody.
    let empty = r#"{"code":0,"data":{"has_more":true,"page_token":"p2","items":[]}}"#;
    let none = r#"{"code":0,"data":{"has_more":false}}"#;
    let (_, out) = done(company(), &[empty, none, empty, &last]);
    assert_eq!(out.people.len(), 1);
    // No data, or more without saying where: nobody knows who is missing.
    for odd in [
        r#"{"code":0,"data":null}"#,
        r#"{"code":0,"data":{}}"#,
        r#"{"code":0,"data":{"has_more":true,"items":[]}}"#,
    ] {
        let (_, out) = play(company(), &[none, odd]);
        assert!(matches!(out, Answer::Unknown(_)), "{odd}");
    }
    // The same page for ever.
    let mut talk = company();
    assert!(matches!(talk.hear(&answer(200, empty)), Answer::More));
    let again = talk.hear(&answer(200, empty));
    assert!(matches!(again, Answer::Unknown(said) if said.code == "endless"));
    // Another one each time, and nobody on any.
    let mut talk = company();
    let mut asked = 0;
    let said = loop {
        asked += 1;
        assert!(asked < 20_000);
        let body = format!(
            r#"{{"code":0,"data":{{"has_more":true,"page_token":"p{asked}","items":[]}}}}"#
        );
        match talk.hear(&answer(200, &body)) {
            Answer::More => {}
            Answer::Unknown(said) => break said,
            other => panic!("{other:?}"),
        }
    };
    assert_eq!(said.code, "endless");
}

#[test]
fn one_that_fails_does_not_stop_the_others() {
    let feishu = feishu();
    let ids = ["om_1", "om_2", "om_3"].map(str::to_owned);
    let fine = r#"{"code":0,"data":{}}"#;
    let old = r#"{"code":230009,"msg":"This operation cannot be performed due to the time limit"}"#;
    let (sent, missed) = done(feishu.take_back("T1", &ids).unwrap(), &[fine, old, fine]);
    assert_eq!((sent.len(), missed.len()), (3, 1));
    assert_eq!((missed[0].id.as_str(), missed[0].why), ("om_2", Why::Wrong));
    assert!(missed[0].said.text.contains("time limit"));
    let read = r#"{"code":0,"data":{"has_more":false,"items":[{"user_id":"ou_1"}]}}"#;
    let (_, seen) = done(feishu.seen("T1", &ids).unwrap(), &[read, old, read]);
    assert_eq!((seen.people.len(), seen.missed.len()), (2, 1));
    // The token has ended: that is so for all.
    let token = r#"{"code":99991663,"msg":"token invalid"}"#;
    let (_, out) = play(feishu.take_back("T1", &ids).unwrap(), &[fine, token]);
    assert!(matches!(out, Answer::Refused(Why::Token, _)));

    let text = Content::Text("a".to_owned());
    let to = message(&["ou_1", "ou_2", "ou_3", "ou_4"], text);
    let send = || feishu.send("T1", &to).unwrap();
    let good = r#"{"code":0,"data":{"message_id":"om_1"}}"#;
    let wrong = r#"{"code":230001,"msg":"invalid receive_id"}"#;
    let (_, out) = done(send(), &[wrong, good, wrong, good]);
    let missed: Vec<_> = out.missed.iter().map(|m| m.id.as_str()).collect();
    assert_eq!((out.ids.len(), missed), (2, vec!["ou_1", "ou_3"]));
    // Wrong for everybody: it is the message.
    let (_, out) = play(send(), &[wrong, wrong, wrong]);
    assert!(matches!(out, Answer::Refused(Why::Wrong, said) if said.code == "230001"));
}
