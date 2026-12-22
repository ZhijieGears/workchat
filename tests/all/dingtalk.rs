use serde_json::{Value, json};
use workchat::{
    Answer, Back, Contact, Content, DingTalk, DingTalkKeys, Error, How, Login, Office, Place,
    Standing, What, Why,
};

use crate::common::{Heard, call, card, done, file, message, play, pushed};

fn keys() -> DingTalkKeys {
    // From the example their developers give.
    DingTalkKeys {
        app: "ding6ccabc44d2c8d38b".to_owned(),
        secret: "secret".to_owned(),
        agent: 41,
        corp: "ding9".to_owned(),
        push_token: "mryue".to_owned(),
        push_key: "Yue0EfdN5900c1ce5cf6A152c63DDe1808a60c5ecd7".to_owned(),
    }
}

fn dingtalk() -> DingTalk {
    DingTalk::new(&keys()).unwrap()
}

/// A field of a form that was sent.
fn field(sent: &Heard, name: &str) -> String {
    let address = format!("/?{}", sent.body).parse::<http::Uri>().unwrap();
    let all = address.query().unwrap().split('&');
    let found = all.filter_map(|f| f.split_once('=')).find(|f| f.0 == name);
    let mut out = Vec::new();
    let mut bytes = found.unwrap().1.bytes();
    while let Some(byte) = bytes.next() {
        if byte == b'%' {
            let two = [bytes.next().unwrap(), bytes.next().unwrap()];
            out.push(u8::from_str_radix(std::str::from_utf8(&two).unwrap(), 16).unwrap());
        } else {
            out.push(byte);
        }
    }
    String::from_utf8(out).unwrap()
}

#[test]
fn the_token_comes() {
    let (sent, token) = done(
        dingtalk().token().unwrap(),
        &[r#"{"accessToken":"T1","expireIn":7200}"#],
    );
    assert_eq!(
        sent[0].uri,
        "https://api.dingtalk.com/v1.0/oauth2/accessToken"
    );
    assert_eq!(
        sent[0].json(),
        json!({"appKey": "ding6ccabc44d2c8d38b", "appSecret": "secret"})
    );
    assert_eq!((token.text.as_str(), token.seconds), ("T1", 7200));
}

#[test]
fn somebody_logs_in_by_browser() {
    let dingtalk = dingtalk();
    let page = dingtalk.login_page("https://example.com/in", "S1", Place::Browser);
    assert_eq!(
        page.unwrap(),
        "https://login.dingtalk.com/oauth2/auth?redirect_uri=https%3A%2F%2Fexample.com%2Fin&response_type=code&client_id=ding6ccabc44d2c8d38b&scope=openid%20corpid&state=S1&prompt=consent&corpId=ding9"
    );
    let inside = dingtalk.login_page("https://example.com/in", "S1", Place::Inside);
    assert_eq!(inside.unwrap_err(), Error::NotOffered("login_page"));
    let came = dingtalk.came_back(&"/in?authCode=C1&state=S1".parse().unwrap());
    assert!(matches!(came.unwrap(), Back::Code { code, .. } if code == "C1"));

    let login = Login {
        code: "C1".to_owned(),
        ..Login::default()
    };
    let who = || dingtalk.who("T1", &login).unwrap();
    let theirs = r#"{"accessToken":"U1","refreshToken":"r","expireIn":7200,"corpId":"ding9"}"#;
    let me = r#"{"nick":"Ada","unionId":"u1","mobile":"13800138000","stateCode":"86","avatarUrl":"https://a/b"}"#;
    let (sent, ada) = done(
        who(),
        &[
            theirs,
            me,
            r#"{"errcode":0,"result":{"contact_type":0,"userid":"ada"}}"#,
        ],
    );
    assert_eq!(
        sent[1].uri,
        "https://api.dingtalk.com/v1.0/contact/users/me"
    );
    assert_eq!(sent[1].bearer, "U1");
    assert_eq!(field(&sent[2], "unionid"), "u1");
    assert_eq!(ada.id, "ada");
    assert_eq!(ada.phone.as_deref(), Some("+8613800138000"));
    assert_eq!(ada.union.as_deref(), Some("u1"));
    let outside = |answers: &[&str]| {
        let (_, out) = play(who(), answers);
        assert!(matches!(out, Answer::Refused(Why::Outside, _)), "{out:?}");
    };
    outside(&[r#"{"accessToken":"U1","corpId":"ding8"}"#]);
    outside(&[theirs, me, r#"{"errcode":60121,"errmsg":"no such user"}"#]);
    // A contact from outside, not one of the company.
    let guest = r#"{"errcode":0,"result":{"contact_type":1,"userid":"x"}}"#;
    outside(&[theirs, me, guest]);
}

#[test]
fn somebody_logs_in_inside() {
    let login = Login {
        code: "C1".to_owned(),
        place: Place::Inside,
        ..Login::default()
    };
    let who = || dingtalk().who("T1", &login).unwrap();
    let good = r#"{"errcode":0,"result":{"userid":"ada","unionid":"u1","name":"Ada"}}"#;
    let (sent, ada) = done(who(), &[good]);
    assert_eq!(
        sent[0].uri,
        "https://oapi.dingtalk.com/topapi/v2/user/getuserinfo?access_token=T1"
    );
    assert_eq!((ada.id.as_str(), ada.name.as_deref()), ("ada", Some("Ada")));
    let (_, old) = play(who(), &[r#"{"errcode":40078,"errmsg":"code"}"#]);
    assert!(matches!(old, Answer::Refused(Why::Code, _)));
}

#[test]
fn the_company_is_read() {
    let empty = r#"{"errcode":0,"result":[]}"#;
    let nobody = r#"{"errcode":0,"result":{"has_more":false,"list":[]}}"#;
    let (sent, company) = done(
        dingtalk().company("T1", 100).unwrap(),
        &[
            r#"{"errcode":0,"result":[{"dept_id":10,"name":"Sales","parent_id":1},{"dept_id":11,"name":"Works","parent_id":1}]}"#,
            r#"{"errcode":0,"result":[{"dept_id":20,"name":"North","parent_id":10}]}"#,
            empty,
            empty,
            nobody,
            r#"{"errcode":0,"result":{"has_more":true,"next_cursor":100,"list":[{"userid":"ada","name":"Ada","dept_id_list":[1,10],"leader":true,"active":true,"job_number":"7","mobile":"13800138000","state_code":"86"}]}}"#,
            r#"{"errcode":0,"result":{"has_more":false,"list":[{"userid":"bob","name":"Bob","dept_id_list":[10],"active":false}]}}"#,
            nobody,
            r#"{"errcode":0,"result":{"has_more":false,"list":[{"userid":"bob","name":"Bob","dept_id_list":[10]}]}}"#,
        ],
    );
    assert_eq!(field(&sent[1], "dept_id"), "10");
    assert_eq!(field(&sent[6], "cursor"), "100");
    let ids: Vec<_> = company.departments.iter().map(|d| d.id.as_str()).collect();
    assert_eq!(ids, ["10", "11", "20"]);
    assert_eq!(company.departments[0].leads, ["ada"]);
    assert_eq!(company.departments[2].parent.as_deref(), Some("10"));
    assert_eq!(company.people.len(), 2);
    assert_eq!(company.people[0].departments, ["10"]);
    assert_eq!(company.people[0].number.as_deref(), Some("7"));
    assert_eq!(company.people[1].standing, Standing::Waiting);
}

#[test]
fn a_card_is_sent_changed_seen_and_taken_back() {
    let dingtalk = dingtalk();
    let people: Vec<String> = (0..7).map(|n| format!("p{n}")).collect();
    let people: Vec<&str> = people.iter().map(String::as_str).collect();
    let talk = dingtalk.send("T1", &message(&people, Content::Card(card())));
    // A state can be shown to five at once.
    let (sent, out) = done(
        talk.unwrap(),
        &[
            r#"{"errcode":0,"task_id":256271667526}"#,
            r#"{"errcode":0,"task_id":2}"#,
        ],
    );
    assert_eq!(field(&sent[0], "userid_list"), "p0,p1,p2,p3,p4");
    let body: Value = serde_json::from_str(&field(&sent[1], "msg")).unwrap();
    assert_eq!(body["oa"]["status_bar"]["status_value"], "Waiting");
    assert_eq!(
        body["oa"]["body"]["form"][0],
        json!({"key": "Amount: ", "value": "€ 40.00"})
    );
    assert_eq!(out.ids, ["256271667526", "2"]);

    let fine = r#"{"errcode":0}"#;
    let mut agreed = card();
    agreed.state.as_mut().unwrap().text = "Agreed".to_owned();
    let (sent, none) = done(
        dingtalk.change("T1", &out.ids, &agreed).unwrap(),
        &[fine, fine],
    );
    assert_eq!(none, []);
    assert_eq!(field(&sent[1], "status_value"), "Agreed");
    let (_, seen) = done(
        dingtalk.seen("T1", &out.ids[..1]).unwrap(),
        &[
            r#"{"errcode":0,"send_result":{"read_user_id_list":["p0"],"unread_user_id_list":["p1"],"forbidden_user_id_list":["p2"]}}"#,
        ],
    );
    let how: Vec<_> = seen
        .people
        .iter()
        .map(|s| (s.person.as_str(), s.how))
        .collect();
    assert_eq!(
        how,
        [
            ("p0", How::Read),
            ("p1", How::Unread),
            ("p2", How::Missed(Why::Often))
        ]
    );
    let (sent, none) = done(dingtalk.take_back("T1", &out.ids[1..]).unwrap(), &[fine]);
    assert_eq!(none, []);
    assert_eq!(field(&sent[0], "msg_task_id"), "2");
}

#[test]
fn a_message_keeps_to_two_kilobytes() {
    let dingtalk = dingtalk();
    let mut long = card();
    long.text = "很长".repeat(3_000);
    let talk = dingtalk.send("T1", &message(&["ada"], Content::Card(long.clone())));
    let talk = talk.unwrap();
    let sent = Heard {
        how: String::new(),
        uri: String::new(),
        body: String::from_utf8(talk.request().body().clone()).unwrap(),
        bearer: String::new(),
    };
    let body = field(&sent, "msg");
    assert!((1_900..=2_048).contains(&body.len()), "{}", body.len());
    long.rows = vec![("a".to_owned(), "b".repeat(3_000))];
    let error = dingtalk.send("T1", &message(&["ada"], Content::Card(long)));
    assert_eq!(error.unwrap_err(), Error::BadField("card"));
    let text = message(&["ada"], Content::Text("a".repeat(3_000)));
    let error = dingtalk.send("T1", &text).unwrap_err();
    assert_eq!(error, Error::BadField("text"));
}

#[test]
fn a_picture_goes_first_and_people_are_found() {
    let dingtalk = dingtalk();
    let picture = Content::Picture(file("a.png"));
    let (sent, _) = done(
        dingtalk.send("T1", &message(&["ada"], picture)).unwrap(),
        &[
            r#"{"errcode":0,"media_id":"@F1","type":"image"}"#,
            r#"{"errcode":0,"task_id":1}"#,
        ],
    );
    let body: Value = serde_json::from_str(&field(&sent[1], "msg")).unwrap();
    assert_eq!(
        body,
        json!({"msgtype": "image", "image": {"media_id": "@F1"}})
    );
    let mail = Contact::Email("a@b".to_owned());
    let error = dingtalk.find("T1", &mail).unwrap_err();
    assert_eq!(error, Error::NotOffered("email"));
    let phone = Contact::Phone("+8613800138000".to_owned());
    let (sent, none) = done(
        dingtalk.find("T1", &phone).unwrap(),
        &[r#"{"errcode":60121,"errmsg":"none"}"#],
    );
    assert_eq!(
        (field(&sent[0], "mobile").as_str(), none),
        ("13800138000", None)
    );
}

/// The example their developers give.
#[test]
fn what_they_push_is_opened_and_answered() {
    let dingtalk = dingtalk();
    let secret = "0vJiX6vliEpwG3U45CtXqi+m8PXbQRARJ8p8BbDuD1EMTDf0jKpQ79QS93qEk7XHpP6u+oTTrd15NRPvNvmBKyDCYxxOK+HZeKju4yhELOFchzNukR+t8SB/qk4ROMu3";
    let body = json!({ "encrypt": secret }).to_string();
    let good = "https://example.com/push?signature=03044561471240d4a14bb09372dfcfd4fd0e40cb&timestamp=1608001896814&nonce=WL4PK6yA";
    let out = dingtalk.events(&pushed(good, &body), &call()).unwrap();
    // They only try the address.
    assert!(out.events.is_empty());
    let reply: Value = serde_json::from_slice(out.reply.body()).unwrap();
    // What we answer can be opened by the same rules.
    let address = format!(
        "/push?signature={}&timestamp={}&nonce={}",
        reply["msg_signature"].as_str().unwrap(),
        reply["timeStamp"].as_str().unwrap(),
        reply["nonce"].as_str().unwrap()
    );
    let back = json!({ "encrypt": reply["encrypt"] }).to_string();
    // `success` is no event.
    let error = dingtalk.events(&pushed(&address, &back), &call());
    assert_eq!(error.unwrap_err(), Error::Damaged);
    let bad = good.replace("03044", "13044");
    let error = dingtalk.events(&pushed(&bad, &body), &call()).unwrap_err();
    assert_eq!(error, Error::BadSignature);
}

/// Closes something as `DingTalk` does: with our own answer to it, whose form is the same.
fn read(event: &Value) -> Vec<workchat::Event> {
    use aws_lc_rs::cipher::{AES_256, EncryptingKey, EncryptionContext, UnboundCipherKey};
    use base64::Engine;
    use base64::engine::general_purpose::STANDARD;
    let keys = keys();
    let key = STANDARD
        .decode("Yue0EfdN5900c1ce5cf6A152c63DDe1808a60c5ecd4=")
        .unwrap();
    let text = event.to_string();
    let mut plain = b"0123456789abcdef".to_vec();
    plain.extend_from_slice(&u32::try_from(text.len()).unwrap().to_be_bytes());
    plain.extend_from_slice(text.as_bytes());
    plain.extend_from_slice(keys.app.as_bytes());
    let fill = 32 - plain.len() % 32;
    plain.resize(plain.len() + fill, u8::try_from(fill).unwrap());
    let start: [u8; 16] = key[..16].try_into().unwrap();
    EncryptingKey::cbc(UnboundCipherKey::new(&AES_256, &key).unwrap())
        .unwrap()
        .less_safe_encrypt(&mut plain, EncryptionContext::Iv128(start.into()))
        .unwrap();
    let secret = STANDARD.encode(&plain);
    let mut parts = [keys.push_token.as_str(), "1", "2", secret.as_str()];
    parts.sort_unstable();
    let hashed = aws_lc_rs::digest::digest(
        &aws_lc_rs::digest::SHA1_FOR_LEGACY_USE_ONLY,
        parts.concat().as_bytes(),
    );
    let signature: String = hashed.as_ref().iter().map(|b| format!("{b:02x}")).collect();
    let address = format!("/push?signature={signature}&timestamp=1&nonce=2");
    let body = json!({ "encrypt": secret }).to_string();
    let out = dingtalk().events(&pushed(&address, &body), &call());
    out.unwrap().events
}

#[test]
fn events_are_read() {
    let two = json!({"EventType": "user_modify_org", "eventId": "e1", "timeStamp": "1608017258073", "userId": ["ada", "bob"]});
    let events = read(&two);
    let ids: Vec<_> = events.iter().map(|e| e.id.as_str()).collect();
    assert_eq!(ids, ["e1-0", "e1-1"]);
    assert_eq!(events[1].what, What::Person("bob".to_owned()));
    assert_eq!(events[0].at.unwrap().as_millisecond(), 1_608_017_258_073);
    let left = json!({"EventType": "user_leave_org", "TimeStamp": 1_608_017_258_073_i64, "UserId": ["ada"]});
    let events = read(&left);
    assert_eq!(events[0].what, What::PersonGone("ada".to_owned()));
    assert_eq!(read(&left)[0].id, events[0].id);
    let department = json!({"EventType": "org_dept_create", "DeptId": [1]});
    assert_eq!(read(&department)[0].what, What::Departments);
    let other = json!({"EventType": "label_conf_add"});
    let what = &read(&other)[0].what;
    assert_eq!(*what, What::Other("label_conf_add".to_owned()));
}

#[test]
fn a_company_that_is_read_in_part_is_not_a_company() {
    let company = || dingtalk().company("T1", 100).unwrap();
    let none = r#"{"errcode":0,"result":[]}"#;
    let page = |cursor: usize, more: bool| {
        format!(
            r#"{{"errcode":0,"result":{{"has_more":{more},"next_cursor":{cursor},"list":[]}}}}"#
        )
    };
    let odd = r#"{"errcode":0,"result":{"has_more":true,"list":[]}}"#;
    for answers in [
        &[r#"{"errcode":0}"#][..],
        &[none, r#"{"errcode":0}"#],
        &[none, odd],
    ] {
        let (_, out) = play(company(), answers);
        assert!(matches!(out, Answer::Unknown(_)), "{answers:?}");
    }
    let (_, out) = play(company(), &[none, &page(5, true), &page(5, true)]);
    assert!(matches!(out, Answer::Unknown(said) if said.code == "endless"));
    let (_, out) = done(company(), &[none, &page(5, true), &page(0, false)]);
    assert!(out.people.is_empty());
    // Closed while it was read: once when its own departments are asked for, once its people.
    let sales = r#"{"errcode":0,"result":[{"dept_id":10,"name":"Sales","parent_id":1}]}"#;
    let gone = r#"{"errcode":60003,"errmsg":"department not found"}"#;
    let (_, out) = done(company(), &[sales, gone, &page(0, false), gone]);
    assert_eq!(out.departments.len(), 1);
}

#[test]
fn an_event_about_nobody_is_another() {
    let nobody = json!({"EventType": "user_leave_org", "UserId": [""]});
    let what = &read(&nobody)[0].what;
    assert_eq!(*what, What::Other("user_leave_org".to_owned()));
}
