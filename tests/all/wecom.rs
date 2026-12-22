use http::Request;
use serde_json::json;
use workchat::{
    Answer, Back, Contact, Content, Error, Login, Office, Place, Standing, WeCom, WeComKeys, What,
    Why,
};

use crate::common::{answer, call, card, done, file, message, play, pushed};

fn keys() -> WeComKeys {
    // From their documents.
    WeComKeys {
        corp: "wx5823bf96d3bd56c7".to_owned(),
        agent: 218,
        secret: "secret".to_owned(),
        push_token: "QDG6eK".to_owned(),
        push_key: "jWmYm7qr5nMoAUwZRjGtBxmz3KA1tkAj3ykkR6q2B2C".to_owned(),
        ..WeComKeys::default()
    }
}

fn wecom() -> WeCom {
    WeCom::new(&keys()).unwrap()
}

#[test]
fn the_token_comes() {
    let (sent, token) = done(
        wecom().token().unwrap(),
        &[r#"{"errcode":0,"errmsg":"ok","access_token":"T1","expires_in":7200}"#],
    );
    assert_eq!(sent[0].how, "GET");
    assert_eq!(
        sent[0].uri,
        "https://qyapi.weixin.qq.com/cgi-bin/gettoken?corpid=wx5823bf96d3bd56c7&corpsecret=secret"
    );
    assert_eq!((token.text.as_str(), token.seconds), ("T1", 7200));
    let wrong = r#"{"errcode":40001,"errmsg":"invalid credential"}"#;
    let (_, wrong) = play(wecom().token().unwrap(), &[wrong]);
    assert!(matches!(wrong, Answer::Refused(Why::Rights, said) if said.code == "40001"));
}

#[test]
fn somebody_logs_in() {
    let wecom = wecom();
    let back = "https://example.com/in?a=1";
    assert_eq!(
        wecom.login_page(back, "S1", Place::Browser).unwrap(),
        "https://login.work.weixin.qq.com/wwlogin/sso/login?login_type=CorpApp&appid=wx5823bf96d3bd56c7&agentid=218&redirect_uri=https%3A%2F%2Fexample.com%2Fin%3Fa%3D1&state=S1"
    );
    let inside = wecom.login_page(back, "S1", Place::Inside).unwrap();
    assert!(inside.contains("scope=snsapi_base") && inside.ends_with("#wechat_redirect"));
    let came = |address: &str| wecom.came_back(&address.parse().unwrap());
    assert_eq!(
        came("https://example.com/in?a=1&code=C1&state=S1").unwrap(),
        Back::Code {
            code: "C1".to_owned(),
            state: "S1".to_owned()
        }
    );
    // Whoever refuses comes back with the state only.
    assert_eq!(
        came("/in?state=S1").unwrap(),
        Back::Denied {
            state: "S1".to_owned()
        }
    );
    assert_eq!(came("/in?code=C1").unwrap_err(), Error::Damaged);

    let login = Login {
        code: "C1".to_owned(),
        ..Login::default()
    };
    let who = || wecom.who("T1", &login).unwrap();
    let (sent, person) = done(who(), &[r#"{"errcode":0,"userid":"ada"}"#]);
    assert!(
        sent[0]
            .uri
            .ends_with("/auth/getuserinfo?access_token=T1&code=C1")
    );
    assert_eq!(person.id, "ada");
    let (sent, person) = done(
        who(),
        &[
            r#"{"errcode":0,"userid":"ada","user_ticket":"K"}"#,
            r#"{"errcode":0,"userid":"ada","mobile":"13800138000","biz_mail":"ada@example.com"}"#,
        ],
    );
    assert_eq!(sent[1].json(), json!({"user_ticket": "K"}));
    assert_eq!(person.phone.as_deref(), Some("+8613800138000"));
    assert_eq!(person.email.as_deref(), Some("ada@example.com"));
    let (_, guest) = play(who(), &[r#"{"errcode":0,"openid":"o"}"#]);
    assert!(matches!(guest, Answer::Refused(Why::Outside, _)));
    let (_, old) = play(who(), &[r#"{"errcode":40029,"errmsg":"invalid code"}"#]);
    assert!(matches!(old, Answer::Refused(Why::Code, _)));
    // Two answers about different people.
    let (_, other) = play(
        who(),
        &[
            r#"{"errcode":0,"userid":"ada","user_ticket":"K"}"#,
            r#"{"errcode":0,"userid":"bob"}"#,
        ],
    );
    assert!(matches!(other, Answer::Unknown(_)));
}

const DEPARTMENTS: &str = r#"{"errcode":0,"department":[
    {"id":1,"name":"Company","parentid":0},
    {"id":2,"name":"Sales","parentid":1,"department_leader":["ada"]},
    {"id":3,"name":"North","parentid":2}]}"#;

#[test]
fn the_company_is_read() {
    let wecom = wecom();
    let answers = [
        DEPARTMENTS,
        r#"{"errcode":0,"userlist":[{"userid":"boss","name":"boss","department":[1],"status":1}]}"#,
        r#"{"errcode":0,"userlist":[{"userid":"ada","name":"Ada","department":[1,2],"position":"Head","status":1,"direct_leader":["boss"]}]}"#,
        r#"{"errcode":0,"userlist":[{"userid":"ada","department":[2]},{"userid":"bob","department":[3],"status":4},{"userid":"eve","department":[3],"status":2}]}"#,
    ];
    let (sent, company) = done(wecom.company("T1", 100).unwrap(), &answers);
    assert!(
        sent[3]
            .uri
            .ends_with("/user/list?access_token=T1&department_id=3")
    );
    let departments: Vec<_> = company
        .departments
        .iter()
        .map(|d| (d.id.as_str(), d.parent.as_deref(), d.leads.len()))
        .collect();
    assert_eq!(departments, [("2", None, 1), ("3", Some("2"), 0)]);
    let people: Vec<_> = company
        .people
        .iter()
        .map(|p| (p.id.as_str(), p.standing))
        .collect();
    assert_eq!(
        people,
        [
            ("ada", Standing::Active),
            ("bob", Standing::Waiting),
            ("boss", Standing::Active),
            ("eve", Standing::Stopped),
        ]
    );
    let ada = &company.people[0];
    assert_eq!(ada.departments, ["2"]);
    assert_eq!(ada.boss.as_deref(), Some("boss"));
    // The id in place of a name is no name.
    assert_eq!(company.people[2].name, None);
    let (_, many) = play(wecom.company("T1", 3).unwrap(), &answers[..3]);
    assert!(matches!(many, Answer::Refused(Why::Many, _)));
}

#[test]
fn somebody_is_found() {
    let wecom = wecom();
    let none = r#"{"errcode":60111,"errmsg":"userid not found"}"#;
    let (_, person) = done(wecom.person("T1", "ada").unwrap(), &[none]);
    assert_eq!(person, None);
    assert_eq!(
        wecom.person("T1", "a/b").unwrap_err(),
        Error::BadField("id")
    );
    let phone = Contact::Phone("+8613800138000".to_owned());
    let (sent, found) = done(
        wecom.find("T1", &phone).unwrap(),
        &[r#"{"errcode":0,"userid":"ada"}"#],
    );
    assert_eq!(sent[0].json(), json!({"mobile": "13800138000"}));
    assert_eq!(found.as_deref(), Some("ada"));
    let mail = Contact::Email("ada@example.com".to_owned());
    let (sent, found) = done(
        wecom.find("T1", &mail).unwrap(),
        &[none, r#"{"errcode":0,"userid":"ada"}"#],
    );
    assert_eq!(sent[1].json()["email_type"], 2);
    assert_eq!(found.as_deref(), Some("ada"));
}

#[test]
fn a_card_is_sent_and_taken_back() {
    let wecom = wecom();
    let talk = wecom.send(
        "T1",
        &message(&["Ada", "bob", "Ada"], Content::Card(card())),
    );
    let (sent, out) = done(
        talk.unwrap(),
        &[r#"{"errcode":0,"invaliduser":"ada","msgid":"m1"}"#],
    );
    assert_eq!(
        sent[0].json(),
        json!({
            "agentid": 218,
            "touser": "Ada|bob",
            "msgtype": "textcard",
            "textcard": {
                "title": "Order 17 waits for you",
                "description": "<div class=\"highlight\">Waiting</div><div class=\"normal\">Two chairs &lt;b&gt;&amp;&lt;/b&gt;</div><div class=\"gray\">Amount: € 40.00</div>",
                "url": "https://example.com/orders/17?a=1&b=2",
            },
        })
    );
    assert_eq!(out.ids, ["m1"]);
    let missed = &out.missed[0];
    assert_eq!((missed.id.as_str(), missed.why), ("Ada", Why::NotFound));
    let (sent, none) = done(
        wecom.take_back("T1", &["m1".to_owned()]).unwrap(),
        &[r#"{"errcode":0}"#],
    );
    assert_eq!(none, []);
    assert_eq!(sent[0].json(), json!({"msgid": "m1"}));
    assert_eq!(
        wecom.seen("T1", &out.ids).unwrap_err(),
        Error::NotOffered("seen")
    );
}

#[test]
fn a_long_card_keeps_to_what_is_shown() {
    let mut long = card();
    long.text = "&".repeat(5_000);
    let talk = wecom().send("T1", &message(&["ada"], Content::Card(long)));
    let words = talk.unwrap();
    let body: serde_json::Value = serde_json::from_slice(words.request().body()).unwrap();
    let words = body["textcard"]["description"].as_str().unwrap();
    assert!(words.chars().count() <= 512, "{}", words.chars().count());
    assert!(words.ends_with("</div>") && words.contains("&amp;…"));
}

#[test]
fn thousands_get_it_in_several_requests() {
    let people: Vec<String> = (0..2_500).map(|n| format!("p{n}")).collect();
    let people: Vec<&str> = people.iter().map(String::as_str).collect();
    let text = message(&people, Content::Text("Closed on Friday".to_owned()));
    let mut keys = keys();
    keys.same_within = 1800;
    let wecom = WeCom::new(&keys).unwrap();
    let good = r#"{"errcode":0,"msgid":"m1"}"#;
    let (sent, out) = done(wecom.send("T1", &text).unwrap(), &[good, good, good]);
    assert_eq!(sent[0].json()["duplicate_check_interval"], 1800);
    let last = sent[2].json();
    assert_eq!(last["touser"].as_str().unwrap().split('|').count(), 500);
    assert_eq!(out.ids.len(), 3);
    // The second thousand is refused: the first has it, and we have to know.
    let rights = r#"{"errcode":48002,"errmsg":"api forbidden"}"#;
    let (_, out) = done(wecom.send("T1", &text).unwrap(), &[good, rights]);
    assert_eq!((out.ids.len(), out.missed.len()), (1, 1_500));
    let missed = &out.missed[0];
    assert_eq!((missed.id.as_str(), missed.why), ("p1000", Why::Rights));
    assert_eq!(missed.said.text, "api forbidden");
    // No answer to the second: what was sent is known all the same.
    let mut talk = wecom.send("T1", &text).unwrap();
    assert!(matches!(talk.hear(&answer(200, good)), Answer::More));
    assert!(matches!(talk.hear(&answer(502, "")), Answer::Unknown(_)));
    let out = talk.give_up().unwrap();
    assert_eq!(out.ids, ["m1"]);
    let of = |why| out.missed.iter().filter(|m| m.why == why).count();
    assert_eq!((of(Why::Unsure), of(Why::Untried)), (1000, 500));
    assert!(wecom.take_back("T1", &out.ids).unwrap().give_up().is_none());
}

#[test]
fn what_comes_too_often_waits_and_what_is_unknown_is_asked_again() {
    let text = message(&["ada"], Content::Text("a".to_owned()));
    let mut talk = wecom().send("T1", &text).unwrap();
    let first = talk.request().body().clone();
    let often = talk.hear(&answer(200, r#"{"errcode":45009,"errmsg":"limit"}"#));
    assert!(matches!(often, Answer::Refused(Why::Often, _)));
    let gone = talk.hear(&answer(502, "<html>"));
    assert!(matches!(gone, Answer::Unknown(_)));
    assert_eq!(talk.request().body(), &first);
    let good = talk.hear(&answer(200, r#"{"errcode":0,"msgid":"m1"}"#));
    assert!(matches!(good, Answer::Done(_)));
    let more = talk.hear(&answer(200, r#"{"errcode":0,"msgid":"m1"}"#));
    assert!(matches!(more, Answer::Unknown(said) if said.code == "over"));
}

#[test]
fn a_file_goes_first() {
    let talk = wecom().send("T1", &message(&["ada"], Content::File(file("账单.pdf"))));
    let (sent, _) = done(
        talk.unwrap(),
        &[
            r#"{"errcode":0,"type":"file","media_id":"F1"}"#,
            r#"{"errcode":0,"msgid":"m1"}"#,
        ],
    );
    assert!(
        sent[0]
            .uri
            .ends_with("/media/upload?access_token=T1&type=file")
    );
    assert!(sent[0].body.contains(
        "name=\"media\"; filename=\"账单.pdf\"\r\nContent-Type: application/octet-stream\r\n\r\n%PDF-1.7 and more\r\n--"
    ));
    assert_eq!(sent[1].json()["file"], json!({"media_id": "F1"}));
}

/// The example in their documents.
#[test]
fn what_they_push_is_opened() {
    let wecom = wecom();
    let secret = include_str!("../wecom.txt");
    let body = format!(
        "<xml><ToUserName><![CDATA[wx5823bf96d3bd56c7]]></ToUserName><Encrypt><![CDATA[{secret}]]></Encrypt><AgentID><![CDATA[218]]></AgentID></xml>"
    );
    let at = |signature: &str| {
        format!(
            "https://example.com/push?msg_signature={signature}&timestamp=1409659813&nonce=1372623149"
        )
    };
    let good = at("477715d11cdb4164915debcba66cb864d751f3e6");
    let out = wecom.events(&pushed(&good, &body), &call()).unwrap();
    assert_eq!(out.reply.status(), 200);
    assert!(out.reply.body().is_empty());
    let [event] = &out.events[..] else { panic!() };
    assert_eq!(event.id, "4561255354251345929");
    assert_eq!(event.at.unwrap().as_second(), 1_409_659_813);
    assert_eq!(
        event.what,
        What::Wrote {
            person: "mycreate".to_owned(),
            text: "hello".to_owned(),
            kind: "text".to_owned(),
            group: false
        }
    );
    let bad = at("477715d11cdb4164915debcba66cb864d751f3e7");
    let bad = wecom.events(&pushed(&bad, &body), &call()).unwrap_err();
    assert_eq!(bad, Error::BadSignature);
    let mut keys = keys();
    keys.corp = "other".to_owned();
    let other = WeCom::new(&keys).unwrap();
    let other = other.events(&pushed(&good, &body), &call()).unwrap_err();
    assert_eq!(other, Error::NotOurs);
    let broken = wecom.events(&pushed(&good, "<xml><Encrypt>"), &call());
    assert_eq!(broken.unwrap_err(), Error::Damaged);
}

/// Closes something as `WeCom` does, by the same steps written once more.
fn closed(text: &str) -> (String, String) {
    use aws_lc_rs::cipher::{AES_256, EncryptingKey, EncryptionContext, UnboundCipherKey};
    use base64::Engine;
    use base64::engine::general_purpose::STANDARD;
    let key = STANDARD
        .decode("jWmYm7qr5nMoAUwZRjGtBxmz3KA1tkAj3ykkR6q2B2A=")
        .unwrap();
    let mut plain = b"0123456789abcdef".to_vec();
    plain.extend_from_slice(&u32::try_from(text.len()).unwrap().to_be_bytes());
    plain.extend_from_slice(text.as_bytes());
    plain.extend_from_slice(b"wx5823bf96d3bd56c7");
    let fill = 32 - plain.len() % 32;
    plain.resize(plain.len() + fill, u8::try_from(fill).unwrap());
    let start: [u8; 16] = key[..16].try_into().unwrap();
    EncryptingKey::cbc(UnboundCipherKey::new(&AES_256, &key).unwrap())
        .unwrap()
        .less_safe_encrypt(&mut plain, EncryptionContext::Iv128(start.into()))
        .unwrap();
    let secret = STANDARD.encode(&plain);
    let mut parts = ["QDG6eK", "1", "2", secret.as_str()];
    parts.sort_unstable();
    let hashed = aws_lc_rs::digest::digest(
        &aws_lc_rs::digest::SHA1_FOR_LEGACY_USE_ONLY,
        parts.concat().as_bytes(),
    );
    let signature = hashed.as_ref().iter().map(|b| format!("{b:02x}")).collect();
    (secret, signature)
}

#[test]
fn events_are_read() {
    let read = |inside: &str| {
        let (secret, signature) = closed(&format!(
            "<xml><ToUserName>wx5823bf96d3bd56c7</ToUserName><MsgType>event</MsgType>{inside}</xml>"
        ));
        let address = format!("/push?msg_signature={signature}&timestamp=1&nonce=2");
        let body = format!("<xml><Encrypt>{secret}</Encrypt></xml>");
        let mut out = wecom().events(&pushed(&address, &body), &call()).unwrap();
        out.events.remove(0).what
    };
    let change = |kind: &str, more: &str| {
        read(&format!(
            "<Event>change_contact</Event><ChangeType>{kind}</ChangeType><UserID>ada</UserID>{more}"
        ))
    };
    let ada = || "ada".to_owned();
    assert_eq!(change("create_user", ""), What::Person(ada()));
    assert_eq!(change("update_user", ""), What::Person(ada()));
    assert_eq!(
        change("update_user", "<NewUserID>ada2</NewUserID>"),
        What::PersonRenamed {
            old: ada(),
            new: "ada2".to_owned()
        }
    );
    assert_eq!(change("delete_user", ""), What::PersonGone(ada()));
    assert_eq!(change("update_party", ""), What::Departments);
    // Nobody is named.
    assert_eq!(
        read("<Event>change_contact</Event><ChangeType>delete_user</ChangeType>"),
        What::Other("delete_user".to_owned())
    );
    assert_eq!(
        read("<Event>enter_agent</Event>"),
        What::Other("enter_agent".to_owned())
    );
}

#[test]
fn the_address_is_tried_out() {
    let (secret, signature) = closed("1616140317555161061");
    let mut address = "/push?timestamp=1&nonce=2&msg_signature=".to_owned();
    address += &signature;
    address += "&echostr=";
    address += &secret.replace('+', "%2B").replace('=', "%3D");
    let ask = Request::get(address).body(Vec::new()).unwrap();
    let out = wecom().events(&ask, &call()).unwrap();
    assert!(out.events.is_empty());
    assert_eq!(out.reply.body(), b"1616140317555161061");
    // A push somebody recorded is not read out to them.
    let (secret, signature) = closed("<xml><Content>private</Content></xml>");
    let secret = secret.replace('+', "%2B").replace('=', "%3D");
    let address = format!("/push?timestamp=1&nonce=2&msg_signature={signature}&echostr={secret}");
    let ask = Request::get(address).body(Vec::new()).unwrap();
    assert_eq!(wecom().events(&ask, &call()).unwrap_err(), Error::Damaged);
}

#[test]
fn a_company_that_is_read_in_part_is_not_a_company() {
    let company = || wecom().company("T1", 100).unwrap();
    // No list is not an empty one.
    let (_, none) = play(company(), &[r#"{"errcode":0}"#]);
    assert!(matches!(none, Answer::Unknown(_)));
    let (_, none) = play(company(), &[DEPARTMENTS, r#"{"errcode":0}"#]);
    assert!(matches!(none, Answer::Unknown(_)));
    // Closed while it was read: nobody is in it.
    let nobody = r#"{"errcode":0,"userlist":[]}"#;
    let gone = r#"{"errcode":60003,"errmsg":"department not found"}"#;
    let (_, out) = done(company(), &[DEPARTMENTS, nobody, gone, nobody]);
    assert_eq!(out.departments.len(), 2);
    // Above themselves, or under one that is not there.
    let ring = r#"{"errcode":0,"department":[
        {"id":2,"parentid":3},{"id":3,"parentid":4},{"id":4,"parentid":2},{"id":5,"parentid":5},{"id":6,"parentid":99},{"id":7,"parentid":6}]}"#;
    let (_, out) = done(
        company(),
        &[ring, nobody, nobody, nobody, nobody, nobody, nobody],
    );
    let parents: Vec<_> = out
        .departments
        .iter()
        .map(|d| d.parent.as_deref())
        .collect();
    assert_eq!(parents, [Some("3"), Some("4"), None, None, None, Some("6")]);
}

#[test]
fn a_login_holds_without_what_is_private() {
    let mut keys = keys();
    keys.private = true;
    let wecom = WeCom::new(&keys).unwrap();
    let login = Login {
        code: "C1".to_owned(),
        ..Login::default()
    };
    let first = r#"{"errcode":0,"userid":"ada","user_ticket":"t"}"#;
    let refused = r#"{"errcode":60011,"errmsg":"no privilege"}"#;
    let (_, person) = done(wecom.who("T1", &login).unwrap(), &[first, refused]);
    assert_eq!((person.id.as_str(), person.phone), ("ada", None));
}

#[test]
fn keys_that_cannot_be_right_are_refused() {
    let bad = |change: fn(&mut WeComKeys)| {
        let mut keys = keys();
        change(&mut keys);
        WeCom::new(&keys).unwrap_err()
    };
    assert_eq!(bad(|k| k.corp.clear()), Error::BadKey("corp"));
    assert_eq!(bad(|k| k.agent = 0), Error::BadKey("agent"));
    assert_eq!(bad(|k| k.push_key.clear()), Error::BadKey("push_key"));
    assert_eq!(bad(|k| k.push_token.clear()), Error::BadKey("push_token"));
    assert_eq!(
        bad(|k| k.same_within = 20_000),
        Error::BadKey("same_within")
    );
    let mut none = keys();
    none.push_key.clear();
    none.push_token.clear();
    let none = WeCom::new(&none).unwrap();
    let error = none.events(&pushed("/a", ""), &call()).unwrap_err();
    assert_eq!(error, Error::BadKey("push_key"));
}
