//! `WeCom`, 企业微信: <https://developer.work.weixin.qq.com/document/>.

use std::collections::VecDeque;
use std::fmt;

use http::{Method, Request, Response, Uri};
use jiff::Timestamp;
use quick_xml::Reader;
use quick_xml::events::Event as Xml;
use serde_json::{Value, json};

use crate::error::Error;
use crate::kinds::{
    Back, Call, Card, Company, Contact, Content, Department, Event, Login, Message, Missed, Office,
    Person, Place, Pushed, Reading, Said, Sent, Standing, Talk, Token, Turn, What, Why,
};
use crate::seal::Seal;
use crate::wire::{
    Book, Fault, Heard, Post, ask, asked, came_back, check, check_call, check_code, check_login,
    check_token, contact, each, find, form, get, hash, is_id, json, more, must, once, outside,
    phone, post, post_file, post_json, put, reply, short, some, text, texts, token, whole,
};

const HOST: &str = "https://qyapi.weixin.qq.com/cgi-bin";

/// The largest picture and file.
const MOST: (usize, usize) = (10 << 20, 20 << 20);

/// The department that is the company itself.
const ROOT: &str = "1";

/// What `WeCom` knows an app by.
#[derive(Clone, Default)]
pub struct WeComKeys {
    /// The company: `CorpID`.
    pub corp: String,
    /// The app: `AgentId`.
    pub agent: u32,
    /// The secret of the app.
    pub secret: String,
    /// Whether a login inside `WeCom` also asks for phone and mail address, which the person has
    /// to agree to. The app has to be allowed it, too.
    pub private: bool,
    /// For how many seconds, up to 14,400, `WeCom` drops a message that is the same as an earlier
    /// one. 0: never.
    pub same_within: u32,
    /// `Token` of what is pushed to us; empty if nothing is.
    pub push_token: String,
    /// `EncodingAESKey` of what is pushed to us; empty if nothing is.
    pub push_key: String,
}

impl fmt::Debug for WeComKeys {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("WeComKeys").finish_non_exhaustive()
    }
}

/// `WeCom`, 企业微信.
#[derive(Clone)]
pub struct WeCom {
    keys: WeComKeys,
    seal: Option<Seal>,
}

impl fmt::Debug for WeCom {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("WeCom").finish_non_exhaustive()
    }
}

impl WeCom {
    /// Checks the form of the keys; whether they are right only `WeCom` knows.
    pub fn new(keys: &WeComKeys) -> Result<Self, Error> {
        if !is_id(&keys.corp) {
            return Err(Error::BadKey("corp"));
        }
        if !is_id(&keys.secret) {
            return Err(Error::BadKey("secret"));
        }
        if keys.agent == 0 {
            return Err(Error::BadKey("agent"));
        }
        if keys.same_within > 14_400 {
            return Err(Error::BadKey("same_within"));
        }
        let seal = if keys.push_token.is_empty() && keys.push_key.is_empty() {
            None
        } else {
            Some(Seal::new(&keys.push_key, &keys.push_token, &keys.corp)?)
        };
        Ok(Self {
            keys: keys.clone(),
            seal,
        })
    }
}

/// An address with the token and some fields.
fn at(path: &str, token: &str, fields: &[(&str, &str)]) -> String {
    let all = std::iter::once(("access_token", token)).chain(fields.iter().copied());
    format!("{HOST}/{path}?{}", form(all))
}

fn judge(answer: &Response<Vec<u8>>) -> Heard<Value> {
    let value = json(answer)?;
    let Some(code) = whole(&value, "errcode") else {
        return Err(Fault::unclear());
    };
    let why = match code {
        0 => return Ok(value),
        -1 => None,
        40014 | 41001 | 42001 => Some(Why::Token),
        40029 | 40078 | 41008 | 42003 | 42022 => Some(Why::Code),
        45009 | 45033 => Some(Why::Often),
        40003 | 40031 | 43004 | 46004 | 50002 | 60003 | 60030 | 60103 | 60111 | 60123 | 81013
        | 82001 | 301021 => Some(Why::NotFound),
        40001 | 40013 | 40056 | 40091 | 41004 | 48002 | 48004 | 50001 | 50003 | 60011 | 60020
        | 301002 => Some(Why::Rights),
        _ => Some(Why::Wrong),
    };
    let said = Said {
        code: code.to_string(),
        text: text(&value, "errmsg"),
    };
    Err(Fault { why, said })
}

fn person(value: &Value) -> Person {
    let phone_ = phone(some(value, "mobile"), "");
    Person {
        id: text(value, "userid"),
        union: None,
        // Where a name may not be shown, the id stands in its place.
        name: some(value, "name").filter(|n| *n != text(value, "userid")),
        phone: phone_,
        email: some(value, "biz_mail").or_else(|| some(value, "email")),
        number: None,
        title: some(value, "position"),
        picture: some(value, "avatar"),
        departments: {
            let mut all = texts(value, "department");
            all.retain(|d| d != ROOT);
            all
        },
        boss: texts(value, "direct_leader").into_iter().next(),
        standing: match whole(value, "status") {
            Some(2) => Standing::Stopped,
            Some(4) => Standing::Waiting,
            Some(5) => Standing::Gone,
            _ => Standing::Active,
        },
    }
}

fn department(value: &Value) -> Department {
    Department {
        id: text(value, "id"),
        name: text(value, "name"),
        parent: some(value, "parentid").filter(|p| p != ROOT && p != "0"),
        leads: texts(value, "department_leader"),
    }
}

/// Words that stand in HTML.
fn html(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    for letter in text.chars() {
        match letter {
            '&' => out.push_str("&amp;"),
            '<' => out.push_str("&lt;"),
            '>' => out.push_str("&gt;"),
            '\n' => out.push_str("<br>"),
            _ => out.push(letter),
        }
    }
    out
}

/// The words of a card, in no more than the 512 letters that are shown.
fn describe(card: &Card) -> String {
    let mut parts = Vec::new();
    if let Some(state) = &card.state {
        parts.push(("highlight", short(&state.text, 64)));
    }
    if !card.text.trim().is_empty() {
        parts.push(("normal", card.text.clone()));
    }
    let rows = card.rows.iter();
    parts.extend(rows.map(|(name, value)| ("gray", format!("{name}: {value}"))));
    let mut out = String::new();
    let mut left: usize = 512;
    for (class, words) in parts {
        let frame = format!("<div class=\"{class}\"></div>").len();
        let Some(room) = left.checked_sub(frame).filter(|r| *r > 1) else {
            break;
        };
        // A letter can become several in HTML: cut until it fits.
        let mut most = room;
        let mut line = html(&short(&words, most));
        while line.chars().count() > room {
            most = most.saturating_sub((line.chars().count() - room).div_ceil(5).max(1));
            line = html(&short(&words, most));
        }
        left -= frame + line.chars().count();
        out.push_str(&format!("<div class=\"{class}\">{line}</div>"));
    }
    out
}

fn uploaded(answer: &Response<Vec<u8>>) -> Heard<String> {
    some(&judge(answer)?, "media_id").ok_or_else(Fault::unclear)
}

fn sent(answer: &Response<Vec<u8>>, to: &[String]) -> Heard<(String, Vec<Missed>)> {
    let value = judge(answer)?;
    let mut missed = Vec::new();
    for (name, why) in [
        ("invaliduser", Why::NotFound),
        ("unlicenseduser", Why::Rights),
    ] {
        for low in text(&value, name).split('|').filter(|p| !p.is_empty()) {
            // They come back in small letters.
            let ours = to.iter().find(|p| p.eq_ignore_ascii_case(low));
            missed.push(Missed {
                id: ours.cloned().unwrap_or_else(|| low.to_owned()),
                why,
                said: Said {
                    code: "0".to_owned(),
                    text: name.to_owned(),
                },
            });
        }
    }
    Ok((text(&value, "msgid"), missed))
}

impl Office for WeCom {
    fn token(&self) -> Result<Talk<Token>, Error> {
        let fields = [
            ("corpid", self.keys.corp.as_str()),
            ("corpsecret", self.keys.secret.as_str()),
        ];
        let request = get(&format!("{HOST}/gettoken?{}", form(fields)))?;
        Ok(ask(request, |answer| {
            token(&judge(answer)?, "access_token", "expires_in")
        }))
    }

    fn login_page(&self, back: &str, state: &str, place: Place) -> Result<String, Error> {
        check_login(back, state)?;
        let agent = self.keys.agent.to_string();
        Ok(match place {
            Place::Browser => {
                let fields = [
                    ("login_type", "CorpApp"),
                    ("appid", self.keys.corp.as_str()),
                    ("agentid", &agent),
                    ("redirect_uri", back),
                    ("state", state),
                ];
                format!(
                    "https://login.work.weixin.qq.com/wwlogin/sso/login?{}",
                    form(fields)
                )
            }
            Place::Inside => {
                let scope = if self.keys.private {
                    "snsapi_privateinfo"
                } else {
                    "snsapi_base"
                };
                let fields = [
                    ("appid", self.keys.corp.as_str()),
                    ("redirect_uri", back),
                    ("response_type", "code"),
                    ("scope", scope),
                    ("state", state),
                    ("agentid", &agent),
                ];
                format!(
                    "https://open.weixin.qq.com/connect/oauth2/authorize?{}#wechat_redirect",
                    form(fields)
                )
            }
        })
    }

    fn came_back(&self, address: &Uri) -> Result<Back, Error> {
        came_back(address, &["code"], "")
    }

    fn who(&self, token: &str, login: &Login) -> Result<Talk<Person>, Error> {
        check_token(token)?;
        check_code(&login.code)?;
        let request = get(&at(
            "auth/getuserinfo",
            token,
            &[("code", login.code.as_str())],
        ))?;
        let detail = at("auth/getuserdetail", token, &[]);
        let mut known = String::new();
        Ok(Talk::new(request, move |answer| {
            let value = match judge(answer) {
                Ok(value) => value,
                // What is private is not told; who it is, is known.
                Err(fault) if !known.is_empty() && !fault.is(Why::Often) && fault.why.is_some() => {
                    return Turn::Done(Person {
                        id: std::mem::take(&mut known),
                        ..Person::default()
                    });
                }
                Err(fault) => return fault.turn(),
            };
            let id = text(&value, "userid");
            if !known.is_empty() {
                // The second answer, with what is private.
                return if id == known {
                    Turn::Done(person(&value))
                } else {
                    Fault::unclear().turn()
                };
            }
            if id.is_empty() {
                let known = find(&value, "openid").or_else(|| find(&value, "external_userid"));
                return if known.is_some() {
                    outside()
                } else {
                    Fault::unclear().turn()
                };
            }
            match some(&value, "user_ticket") {
                Some(ticket) => {
                    known = id;
                    more(post_json(&detail, &json!({ "user_ticket": ticket })))
                }
                None => Turn::Done(Person {
                    id,
                    ..Person::default()
                }),
            }
        }))
    }

    fn company(&self, token: &str, most: usize) -> Result<Talk<Company>, Error> {
        check_token(token)?;
        let request = get(&at("department/list", token, &[]))?;
        let token = token.to_owned();
        let mut book = Book::new(most);
        let mut left: Option<VecDeque<String>> = None;
        // Whether the department asked about may be gone.
        let mut gone = false;
        Ok(Talk::new(request, move |answer| {
            let mut read = || -> Heard<()> {
                let value = match judge(answer) {
                    // Closed since the list was made: nobody is in it any more.
                    Err(fault) if fault.is(Why::NotFound) && gone => return Ok(()),
                    other => other?,
                };
                if left.is_some() {
                    for one in must(&value, "userlist")? {
                        book.person(person(one))?;
                    }
                    return Ok(());
                }
                let mut ids = VecDeque::new();
                for one in must(&value, "department")? {
                    let one = department(one);
                    ids.push_back(one.id.clone());
                    if one.id != ROOT {
                        book.department(one)?;
                    }
                }
                left = Some(ids);
                Ok(())
            };
            if let Err(fault) = read() {
                return fault.turn();
            }
            match left.as_mut().and_then(VecDeque::pop_front) {
                Some(id) => {
                    gone = id != ROOT;
                    more(get(&at("user/list", &token, &[("department_id", &id)])))
                }
                None => Turn::Done(book.close()),
            }
        }))
    }

    fn person(&self, token: &str, id: &str) -> Result<Talk<Option<Person>>, Error> {
        check_token(token)?;
        if !is_id(id) {
            return Err(Error::BadField("id"));
        }
        let request = get(&at("user/get", token, &[("userid", id)]))?;
        Ok(ask(request, |answer| match judge(answer) {
            Ok(value) => Ok(Some(person(&value))),
            Err(Fault {
                why: Some(Why::NotFound),
                ..
            }) => Ok(None),
            Err(fault) => Err(fault),
        }))
    }

    fn find(&self, token: &str, by: &Contact) -> Result<Talk<Option<String>>, Error> {
        check_token(token)?;
        let bare = contact(by)?;
        let (first, second) = match by {
            Contact::Phone(_) => {
                let address = at("user/getuserid", token, &[]);
                (post_json(&address, &json!({ "mobile": bare }))?, None)
            }
            Contact::Email(_) => {
                let address = at("user/get_userid_by_email", token, &[]);
                let make =
                    |kind: u8| post_json(&address, &json!({ "email": bare, "email_type": kind }));
                // The address in the company first, and then their own.
                (make(1)?, Some(make(2)?))
            }
        };
        let mut second = second;
        Ok(Talk::new(first, move |answer| {
            let found = match judge(answer) {
                Ok(value) => some(&value, "userid"),
                Err(Fault {
                    why: Some(Why::NotFound),
                    ..
                }) => None,
                Err(fault) => return fault.turn(),
            };
            match (found, second.take()) {
                (None, Some(next)) => Turn::More(next),
                (found, _) => Turn::Done(found),
            }
        }))
    }

    fn send(&self, token: &str, message: &Message) -> Result<Talk<Sent>, Error> {
        check_token(token)?;
        check(message, MOST)?;
        let mut upload = None;
        let mut body = json!({ "agentid": self.keys.agent });
        let (kind, what) = match &message.what {
            Content::Text(text) if text.len() > 2048 => return Err(Error::BadField("text")),
            Content::Text(text) => ("text", json!({ "content": text })),
            Content::Card(card) => {
                let mut what = json!({
                    "title": short(&card.title, 128),
                    "description": describe(card),
                    "url": card.link,
                });
                if !card.button.trim().is_empty() {
                    put(&mut what, "btntxt", short(&card.button, 4));
                }
                ("textcard", what)
            }
            Content::Picture(file) | Content::File(file) => {
                let picture = matches!(message.what, Content::Picture(_));
                let kind = if picture { "image" } else { "file" };
                let address = at("media/upload", token, &[("type", kind)]);
                upload = Some(post_file(&address, &[], &[], "media", file)?);
                (kind, json!({}))
            }
        };
        put(&mut body, "msgtype", kind);
        put(&mut body, kind, what);
        if self.keys.same_within > 0 {
            put(&mut body, "enable_duplicate_check", 1);
            put(&mut body, "duplicate_check_interval", self.keys.same_within);
        }
        let address = at("message/send", token, &[]);
        let make = move |file: &str, to: &[String]| {
            let mut body = body.clone();
            put(&mut body, "touser", to.join("|"));
            if !file.is_empty() {
                put(&mut body, &format!("{kind}/media_id"), file);
            }
            post_json(&address, &body)
        };
        post(
            &once(&message.to),
            Post {
                at_once: 1000,
                upload,
                file: uploaded,
                make: Box::new(make),
                read: sent,
            },
        )
    }

    fn change(&self, _: &str, _: &[String], _: &Card) -> Result<Talk<Vec<Missed>>, Error> {
        Err(Error::NotOffered("change"))
    }

    fn seen(&self, _: &str, _: &[String]) -> Result<Talk<Reading>, Error> {
        Err(Error::NotOffered("seen"))
    }

    fn take_back(&self, token: &str, ids: &[String]) -> Result<Talk<Vec<Missed>>, Error> {
        check_token(token)?;
        let address = at("message/recall", token, &[]);
        each(
            ids,
            move |id| post_json(&address, &json!({ "msgid": id })),
            |_, _, answer| judge(answer).map(|_| None),
        )
    }

    fn events(&self, sent: &Request<Vec<u8>>, call: &Call) -> Result<Pushed, Error> {
        check_call(call)?;
        let seal = self.seal.as_ref().ok_or(Error::BadKey("push_key"))?;
        let part = |name| asked(sent.uri(), name);
        let (signature, time, nonce) = (part("msg_signature"), part("timestamp"), part("nonce"));
        if sent.method() == Method::GET {
            let text = seal.open(&signature, &time, &nonce, &part("echostr"))?;
            // A push somebody recorded is signed, too, and must not be read out to them.
            if text.contains('<') || text.len() > 256 {
                return Err(Error::Damaged);
            }
            return Ok(Pushed {
                events: Vec::new(),
                reply: reply("text/plain; charset=utf-8", text.into_bytes()),
            });
        }
        let body = std::str::from_utf8(sent.body()).map_err(|_| Error::Damaged)?;
        let secret = field(&flat(body)?, "Encrypt");
        let text = seal.open(&signature, &time, &nonce, &secret)?;
        Ok(Pushed {
            events: vec![event(&text)?],
            reply: reply("text/plain; charset=utf-8", Vec::new()),
        })
    }
}

fn event(text: &str) -> Result<Event, Error> {
    let fields = flat(text)?;
    let part = |name| field(&fields, name);
    let who = part("UserID");
    let change = part("ChangeType");
    let what = match (part("MsgType").as_str(), part("Event").as_str()) {
        ("event", "change_contact") => match change.as_str() {
            "create_user" => What::Person(who),
            "update_user" => match part("NewUserID") {
                new if new.is_empty() => What::Person(who),
                new => What::PersonRenamed { old: who, new },
            },
            "delete_user" => What::PersonGone(who),
            "create_party" | "update_party" | "delete_party" => What::Departments,
            _ => What::Other(change.clone()),
        },
        ("event", name) => What::Other(name.to_owned()),
        (kind, _) => What::Wrote {
            person: part("FromUserName"),
            text: part("Content"),
            kind: kind.to_owned(),
            group: false,
        },
    };
    let nobody = match &what {
        What::Person(who) | What::PersonGone(who) => who.is_empty(),
        What::PersonRenamed { old, .. } => old.is_empty(),
        What::Wrote { person, .. } => person.is_empty(),
        _ => false,
    };
    let what = if nobody {
        What::Other(if change.is_empty() {
            part("MsgType")
        } else {
            change
        })
    } else {
        what
    };
    let number = part("MsgId");
    Ok(Event {
        id: if number.is_empty() {
            hash(text.as_bytes())
        } else {
            number
        },
        at: part("CreateTime")
            .parse()
            .ok()
            .and_then(|s| Timestamp::from_second(s).ok()),
        what,
    })
}

fn field(fields: &[(String, String)], name: &str) -> String {
    let found = fields.iter().find(|f| f.0 == name);
    found.map(|f| f.1.clone()).unwrap_or_default()
}

/// What stands directly under the root of a small XML file.
fn flat(file: &str) -> Result<Vec<(String, String)>, Error> {
    let mut reader = Reader::from_str(file);
    let mut out = Vec::new();
    let mut path: Vec<String> = Vec::new();
    let mut words = String::new();
    loop {
        match reader.read_event().map_err(|_| Error::Damaged)? {
            Xml::Start(tag) => {
                if path.len() > 16 {
                    return Err(Error::Damaged);
                }
                path.push(tag.local_name().as_ref().to_owned());
                words.clear();
            }
            Xml::Text(part) => {
                words.push_str(&part.xml_content(quick_xml::XmlVersion::Implicit1_0));
            }
            Xml::CData(part) => words.push_str(part.as_ref()),
            Xml::GeneralRef(part) => words.push(match part.as_ref() {
                "amp" => '&',
                "lt" => '<',
                "gt" => '>',
                "quot" => '"',
                "apos" => '\'',
                _ => part
                    .resolve_char_ref()
                    .ok()
                    .flatten()
                    .ok_or(Error::Damaged)?,
            }),
            Xml::End(_) => {
                let name = path.pop().ok_or(Error::Damaged)?;
                let said = std::mem::take(&mut words);
                if path.len() == 1 {
                    out.push((name, said.trim().to_owned()));
                }
            }
            Xml::DocType(_) => return Err(Error::Damaged),
            Xml::Eof => break,
            _ => {}
        }
    }
    if out.is_empty() || !path.is_empty() {
        return Err(Error::Damaged);
    }
    Ok(out)
}
