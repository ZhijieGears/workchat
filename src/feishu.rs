//! `Feishu`, 飞书: <https://open.feishu.cn/document/>.

use std::collections::VecDeque;
use std::fmt;

use aws_lc_rs::digest::{SHA256, digest};
use http::{Method, Request, Response, Uri};
use serde_json::{Value, json};

use crate::error::Error;
use crate::kinds::{
    Back, Call, Card, Colour, Company, Contact, Content, Department, Event, How, Login, Message,
    Missed, Office, Person, Place, Pushed, Reading, Said, Seen, Sent, Standing, Talk, Token, Turn,
    What, Why,
};
use crate::wire::{
    Book, Fault, Heard, Post, ask, came_back, check, check_call, check_card, check_code,
    check_login, check_token, contact, decrypt, each, endless, flag, form, from_64, hash, header,
    is_id, is_token, json as read_json, list, millis, more, once, outside, page as read_page,
    phone, post, post_file, post_form, put, reply, request, same, short, some, sorted, text, texts,
    token, unfill, whole,
};

const HOST: &str = "https://open.feishu.cn/open-apis";
const LOGIN: &str = "https://accounts.feishu.cn";

/// The largest picture and file.
const MOST: (usize, usize) = (10 << 20, 30 << 20);

/// The department that is the company itself.
const ROOT: &str = "0";

/// By what people are called.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Ids {
    /// `open_id`: another one for every app, and needs no right.
    #[default]
    Open,
    /// `user_id`: the same for all apps of the company. The app needs the right
    /// `contact:user.employee_id:readonly`.
    User,
}

impl Ids {
    fn name(self) -> &'static str {
        match self {
            Self::Open => "open_id",
            Self::User => "user_id",
        }
    }
}

/// What `Feishu` knows an app by.
#[derive(Clone, Default)]
pub struct FeishuKeys {
    /// `App ID`: `cli_...`.
    pub app: String,
    /// `App Secret`.
    pub secret: String,
    /// By what people are called. Do not change it later: every id would be another.
    pub ids: Ids,
    /// `Verification Token` of what is pushed to us; empty if nothing is.
    pub push_token: String,
    /// `Encrypt Key` of what is pushed to us; empty if nothing is.
    pub push_key: String,
}

impl fmt::Debug for FeishuKeys {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("FeishuKeys").finish_non_exhaustive()
    }
}

/// `Feishu`, 飞书. Make it once and keep it.
#[derive(Clone)]
pub struct Feishu {
    keys: FeishuKeys,
}

impl fmt::Debug for Feishu {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "Feishu({})", self.keys.app)
    }
}

impl Feishu {
    /// Checks the form of the keys; whether they are right only `Feishu` knows.
    pub fn new(keys: &FeishuKeys) -> Result<Self, Error> {
        if !is_id(&keys.app) {
            return Err(Error::BadKey("app"));
        }
        if !is_id(&keys.secret) {
            return Err(Error::BadKey("secret"));
        }
        // Both or none: without the key nothing is signed.
        if keys.push_token.is_empty() != keys.push_key.is_empty() {
            return Err(Error::BadKey(if keys.push_key.is_empty() {
                "push_key"
            } else {
                "push_token"
            }));
        }
        Ok(Self { keys: keys.clone() })
    }

    /// An address with some fields that also says by what people are called.
    fn at(&self, path: &str, fields: &[(&str, &str)]) -> String {
        let kind = ("user_id_type", self.keys.ids.name());
        let all = std::iter::once(kind).chain(fields.iter().copied());
        format!("{HOST}/{path}?{}", form(all))
    }

    /// What is in a push: decrypted, and known to be from them.
    fn open(&self, sent: &Request<Vec<u8>>) -> Result<Vec<u8>, Error> {
        let key = self.keys.push_key.as_str();
        if key.is_empty() {
            return Err(Error::BadKey("push_key"));
        }
        let body: Value = serde_json::from_slice(sent.body()).map_err(|_| Error::Damaged)?;
        let secret = from_64(&text(&body, "encrypt")).ok_or(Error::Damaged)?;
        let opened = secret.split_at_checked(16).and_then(|(start, rest)| {
            let hashed = digest(&SHA256, key.as_bytes());
            let plain = decrypt(hashed.as_ref().try_into().ok()?, start, rest.to_vec())?;
            unfill(plain, 16)
        });
        let given = header(sent.headers(), "x-lark-signature");
        if !given.is_empty() {
            let mut all = Vec::with_capacity(sent.body().len() + 256);
            for part in ["x-lark-request-timestamp", "x-lark-request-nonce"] {
                all.extend_from_slice(header(sent.headers(), part).as_bytes());
            }
            all.extend_from_slice(key.as_bytes());
            all.extend_from_slice(sent.body());
            if !same(&hash(&all), given) {
                return Err(Error::BadSignature);
            }
            return opened.ok_or(Error::Damaged);
        }
        // Only the question whether the address is ours comes without a signature.
        opened
            .filter(|plain| {
                serde_json::from_slice::<Value>(plain)
                    .is_ok_and(|v| text(&v, "type") == "url_verification")
            })
            .ok_or(Error::BadSignature)
    }

    /// The person in what they say about one.
    fn person(&self, value: &Value) -> Person {
        let is = |name: &str| flag(value, &format!("status/{name}"));
        Person {
            id: text(value, self.keys.ids.name()),
            union: some(value, "union_id"),
            name: some(value, "name"),
            phone: phone(some(value, "mobile"), ""),
            email: some(value, "enterprise_email").or_else(|| some(value, "email")),
            number: some(value, "employee_no"),
            title: some(value, "job_title"),
            picture: some(value, "avatar/avatar_240").or_else(|| some(value, "avatar_url")),
            departments: {
                let mut all = texts(value, "department_ids");
                all.retain(|d| d != ROOT);
                all
            },
            boss: some(value, "leader_user_id"),
            standing: if is("is_resigned") || is("is_exited") {
                Standing::Gone
            } else if is("is_frozen") {
                Standing::Stopped
            } else if is("is_unjoin")
                || (value.get("status").is_some_and(Value::is_object) && !is("is_activated"))
            {
                Standing::Waiting
            } else {
                Standing::Active
            },
        }
    }

    /// Whom an event is about.
    fn whom(&self, value: &Value, path: &str) -> String {
        text(value, &format!("{path}/{}", self.keys.ids.name()))
    }

    fn what(&self, kind: &str, event: &Value) -> What {
        let whom = |path| self.whom(event, path);
        let (what, person) = match kind {
            "contact.user.created_v3" | "contact.user.updated_v3" => {
                let who = whom("object");
                (What::Person(who.clone()), who)
            }
            "contact.user.deleted_v3" => {
                let who = whom("object");
                (What::PersonGone(who.clone()), who)
            }
            "contact.department.created_v3"
            | "contact.department.updated_v3"
            | "contact.department.deleted_v3"
            | "contact.scope.updated_v3" => return What::Departments,
            "im.message.message_read_v1" => {
                let person = whom("reader/reader_id");
                let ids = texts(event, "message_id_list");
                (
                    What::Read {
                        person: person.clone(),
                        ids,
                    },
                    person,
                )
            }
            "im.message.receive_v1" => {
                let person = whom("sender/sender_id");
                let content = text(event, "message/content");
                let content: Value = serde_json::from_str(&content).unwrap_or_default();
                let kind = text(event, "message/message_type");
                let words = match kind.as_str() {
                    "text" => text(&content, "text"),
                    "post" => post_words(&content),
                    _ => String::new(),
                };
                (
                    What::Wrote {
                        person: person.clone(),
                        text: words,
                        kind,
                        group: text(event, "message/chat_type") == "group",
                    },
                    person,
                )
            }
            _ => return What::Other(kind.to_owned()),
        };
        // Without the right to see it there is no `user_id`.
        if person.is_empty() {
            What::Other(kind.to_owned())
        } else {
            what
        }
    }
}

fn ask_json(
    method: Method,
    address: &str,
    token: &str,
    body: &Value,
) -> Result<Request<Vec<u8>>, Error> {
    let bearer = format!("Bearer {token}");
    let headers = [
        ("authorization", bearer.as_str()),
        ("content-type", "application/json; charset=utf-8"),
    ];
    request(method, address, &headers, body.to_string().into_bytes())
}

fn ask_with(method: Method, address: &str, token: &str) -> Result<Request<Vec<u8>>, Error> {
    let bearer = format!("Bearer {token}");
    request(
        method,
        address,
        &[("authorization", bearer.as_str())],
        Vec::new(),
    )
}

fn judge(answer: &Response<Vec<u8>>) -> Heard<Value> {
    let value = read_json(answer)?;
    let Some(code) = whole(&value, "code") else {
        return Err(Fault::unclear());
    };
    let limit = answer.status() == 429;
    let why = match code {
        0 if answer.status() == 200 => return Ok(value),
        0 | 20050 | 20072 | 230_049 => None,
        _ if limit => Some(Why::Often),
        11232 | 11247 | 230_020 | 1_000_004 | 1_000_005 | 99_991_400 => Some(Why::Often),
        20005 | 99_991_661 | 99_991_663 | 99_991_664 | 99_991_668 | 99_991_671 | 99_991_677 => {
            Some(Why::Token)
        }
        20003 | 20004 | 20024 | 20049 | 20065 => Some(Why::Code),
        20008 | 20010 | 20021 | 20022 | 20023 | 20066 => Some(Why::Outside),
        41012 | 41050 | 230_011 | 230_013 | 230_029 | 230_034 | 230_035 | 230_053 | 230_110
        | 99_992_351 | 99_992_352 | 99_992_353 | 99_992_354 => Some(Why::NotFound),
        10014 | 20002 | 20009 | 20048 | 20068 | 20069 | 40004 | 230_006 | 230_027 | 99_991_401
        | 99_991_543 | 99_991_672 | 99_991_679 => Some(Why::Rights),
        _ => Some(Why::Wrong),
    };
    let words = some(&value, "msg").or_else(|| some(&value, "error_description"));
    Err(Fault {
        why,
        said: Said {
            code: code.to_string(),
            text: words.unwrap_or_default(),
        },
    })
}

fn colour(colour: Colour) -> &'static str {
    match colour {
        Colour::Grey => "neutral",
        Colour::Orange => "orange",
        Colour::Green => "green",
        Colour::Red => "red",
    }
}

/// A card that can be changed for all who have it.
fn draw(card: &Card) -> Value {
    let plain = |text: &str| json!({ "tag": "plain_text", "content": text });
    let mut header = json!({ "title": plain(&short(&card.title, 200)), "template": "blue" });
    if let Some(state) = &card.state {
        let tag = json!({
            "tag": "text_tag",
            "text": plain(&short(&state.text, 64)),
            "color": colour(state.colour),
        });
        put(&mut header, "text_tag_list", vec![tag]);
    }
    let mut parts = Vec::new();
    if !card.text.trim().is_empty() {
        parts.push(json!({ "tag": "div", "text": plain(&short(&card.text, 2000)) }));
    }
    if !card.rows.is_empty() {
        let fields: Vec<Value> = card
            .rows
            .iter()
            .map(|(name, value)| {
                let words = short(&format!("{name}: {value}"), 200);
                json!({ "is_short": false, "text": plain(&words) })
            })
            .collect();
        parts.push(json!({ "tag": "div", "fields": fields }));
    }
    let button = if card.button.trim().is_empty() {
        "查看"
    } else {
        &card.button
    };
    parts.push(json!({
        "tag": "action",
        "actions": [{ "tag": "button", "text": plain(button), "type": "primary", "url": card.link }],
    }));
    json!({
        "config": { "update_multi": true, "enable_forward": false },
        "card_link": { "url": card.link },
        "header": header,
        "elements": parts,
    })
}

fn picture_there(answer: &Response<Vec<u8>>) -> Heard<String> {
    some(&judge(answer)?, "data/image_key").ok_or_else(Fault::unclear)
}

fn file_there(answer: &Response<Vec<u8>>) -> Heard<String> {
    some(&judge(answer)?, "data/file_key").ok_or_else(Fault::unclear)
}

fn sent(answer: &Response<Vec<u8>>, _: &[String]) -> Heard<(String, Vec<Missed>)> {
    let value = judge(answer)?;
    let id = some(&value, "data/message_id").ok_or_else(Fault::unclear)?;
    Ok((id, Vec::new()))
}

/// What they call the kind of a file.
fn kind_of(name: &str) -> &'static str {
    let end = name.rsplit_once('.').map(|n| n.1.to_ascii_lowercase());
    match end.as_deref() {
        Some("pdf") => "pdf",
        Some("doc" | "docx") => "doc",
        Some("xls" | "xlsx") => "xls",
        Some("ppt" | "pptx") => "ppt",
        _ => "stream",
    }
}

fn check_ids(ids: &[String]) -> Result<(), Error> {
    let fine = |id: &String| {
        is_id(id)
            && id
                .bytes()
                .all(|b| b.is_ascii_alphanumeric() || b == b'_' || b == b'-')
    };
    if ids.iter().all(fine) {
        Ok(())
    } else {
        Err(Error::BadField("ids"))
    }
}

impl Office for Feishu {
    fn token(&self) -> Result<Talk<Token>, Error> {
        let fields = [
            ("grant_type", "client_credentials"),
            ("client_id", self.keys.app.as_str()),
            ("client_secret", self.keys.secret.as_str()),
        ];
        let request = post_form(&format!("{LOGIN}/oauth/v3/token"), &fields)?;
        Ok(ask(request, |answer| {
            token(&judge(answer)?, "access_token", "expires_in")
        }))
    }

    /// The same page in a browser and inside of `Feishu`, where it does not ask.
    fn login_page(&self, back: &str, state: &str, _: Place) -> Result<String, Error> {
        check_login(back, state)?;
        let fields = [
            ("client_id", self.keys.app.as_str()),
            ("response_type", "code"),
            ("redirect_uri", back),
            ("state", state),
        ];
        Ok(format!(
            "{LOGIN}/open-apis/authen/v1/authorize?{}",
            form(fields)
        ))
    }

    fn came_back(&self, address: &Uri) -> Result<Back, Error> {
        came_back(address, &["code"], "error")
    }

    fn who(&self, _: &str, login: &Login) -> Result<Talk<Person>, Error> {
        check_code(&login.code)?;
        let mut fields = vec![
            ("grant_type", "authorization_code"),
            ("client_id", self.keys.app.as_str()),
            ("client_secret", self.keys.secret.as_str()),
            ("code", login.code.as_str()),
        ];
        if !login.back.is_empty() {
            fields.push(("redirect_uri", login.back.as_str()));
        }
        let first = post_form(&format!("{LOGIN}/oauth/v3/token"), &fields)?;
        let us = self.clone();
        let mut asked = false;
        Ok(Talk::new(first, move |answer| {
            let value = match judge(answer) {
                Ok(value) => value,
                Err(Fault {
                    why: Some(Why::Outside),
                    ..
                }) => return outside(),
                Err(fault) => return fault.turn(),
            };
            if !asked {
                let theirs = some(&value, "access_token").filter(|t| is_token(t));
                let Some(theirs) = theirs else {
                    return Fault::unclear().turn();
                };
                asked = true;
                let address = format!("{HOST}/authen/v1/user_info");
                return more(ask_with(Method::GET, &address, &theirs));
            }
            let value = value.get("data").cloned().unwrap_or_default();
            let person = us.person(&value);
            if person.id.is_empty() {
                // They say who it is, but not by the id that was chosen.
                let said = Said {
                    code: "no_id".to_owned(),
                    text: format!("no {} in the answer", us.keys.ids.name()),
                };
                return Turn::Refused(Why::Rights, said);
            }
            Turn::Done(person)
        }))
    }

    fn company(&self, token: &str, most: usize) -> Result<Talk<Company>, Error> {
        check_token(token)?;
        let us = self.clone();
        let token = token.to_owned();
        let departments = {
            let (us, token) = (us.clone(), token.clone());
            move |page: &str| {
                let mut fields = vec![
                    ("department_id_type", "open_department_id"),
                    ("fetch_child", "true"),
                    ("page_size", "50"),
                ];
                if !page.is_empty() {
                    fields.push(("page_token", page));
                }
                let path = format!("contact/v3/departments/{ROOT}/children");
                ask_with(Method::GET, &us.at(&path, &fields), &token)
            }
        };
        let people = {
            let us = us.clone();
            move |id: &str, page: &str| {
                let mut fields = vec![
                    ("department_id_type", "open_department_id"),
                    ("department_id", id),
                    ("page_size", "50"),
                ];
                if !page.is_empty() {
                    fields.push(("page_token", page));
                }
                let address = us.at("contact/v3/users/find_by_department", &fields);
                ask_with(Method::GET, &address, &token)
            }
        };
        let first = departments("")?;
        let mut book = Book::new(most);
        let mut all: VecDeque<String> = VecDeque::from([ROOT.to_owned()]);
        let mut now: Option<String> = None;
        let mut asked = String::new();
        Ok(Talk::new(first, move |answer| {
            let mut next = || -> Heard<Turn<Company>> {
                let value = match judge(answer) {
                    // Closed since the list was made: nobody is in it any more.
                    Err(fault)
                        if fault.is(Why::NotFound) && now.as_ref().is_some_and(|d| d != ROOT) =>
                    {
                        json!({ "data": { "has_more": false } })
                    }
                    other => other?,
                };
                let before = book.count();
                let page = read_page(&value, "data", ["items", "page_token"], &asked)?;
                if let Some(id) = &now {
                    for one in page.items {
                        book.person(us.person(one))?;
                    }
                    if let Some(next) = page.next {
                        book.turned(before)?;
                        asked = next;
                        return Ok(more(people(id, &asked)));
                    }
                } else {
                    for one in page.items {
                        if flag(one, "status/is_deleted") {
                            continue;
                        }
                        let one = Department {
                            id: text(one, "open_department_id"),
                            name: text(one, "name"),
                            parent: some(one, "parent_department_id").filter(|p| p != ROOT),
                            leads: some(one, "leader_user_id").into_iter().collect(),
                        };
                        let id = one.id.clone();
                        if book.department(one)? {
                            all.push_back(id);
                        }
                    }
                    if let Some(next) = page.next {
                        book.turned(before)?;
                        asked = next;
                        return Ok(more(departments(&asked)));
                    }
                }
                now = all.pop_front();
                asked.clear();
                Ok(match &now {
                    Some(id) => more(people(id, "")),
                    None => Turn::Done(book.close()),
                })
            };
            next().unwrap_or_else(Fault::turn)
        }))
    }

    fn person(&self, token: &str, id: &str) -> Result<Talk<Option<Person>>, Error> {
        check_token(token)?;
        if check_ids(std::slice::from_ref(&id.to_owned())).is_err() {
            return Err(Error::BadField("id"));
        }
        let fields = [("department_id_type", "open_department_id")];
        let address = self.at(&format!("contact/v3/users/{id}"), &fields);
        let us = self.clone();
        Ok(ask(
            ask_with(Method::GET, &address, token)?,
            move |answer| match judge(answer) {
                Ok(value) => {
                    let person = value.get("data").and_then(|d| d.get("user"));
                    let person = person.map(|p| us.person(p));
                    person
                        .filter(|p| !p.id.is_empty())
                        .map(Some)
                        .ok_or_else(Fault::unclear)
                }
                Err(Fault {
                    why: Some(Why::NotFound),
                    ..
                }) => Ok(None),
                Err(fault) => Err(fault),
            },
        ))
    }

    fn find(&self, token: &str, by: &Contact) -> Result<Talk<Option<String>>, Error> {
        check_token(token)?;
        let body = match by {
            Contact::Phone(_) => json!({ "mobiles": [contact(by)?] }),
            Contact::Email(_) => json!({ "emails": [contact(by)?] }),
        };
        let address = self.at("contact/v3/users/batch_get_id", &[]);
        let request = ask_json(Method::POST, &address, token, &body)?;
        Ok(ask(request, |answer| {
            let value = judge(answer)?;
            // Whoever is not found is in the list, without an id.
            let mut all = list(&value, "data/user_list").iter();
            Ok(all.find_map(|one| some(one, "user_id")))
        }))
    }

    fn send(&self, token: &str, message: &Message) -> Result<Talk<Sent>, Error> {
        check_token(token)?;
        check(message, MOST)?;
        let bearer = format!("Bearer {token}");
        let headers = [("authorization", bearer.as_str())];
        let mut upload = None;
        let mut there: fn(&Response<Vec<u8>>) -> Heard<String> = file_there;
        let (kind, content) = match &message.what {
            // They take 150 KB with everything around it.
            Content::Text(text) if text.len() > 100_000 => return Err(Error::BadField("text")),
            Content::Text(text) => ("text", json!({ "text": literal(text) })),
            Content::Card(card) => {
                let card = draw(card);
                if card.to_string().len() > 30_000 {
                    return Err(Error::BadField("card"));
                }
                ("interactive", card)
            }
            Content::Picture(file) => {
                let address = format!("{HOST}/im/v1/images");
                let fields = [("image_type", "message")];
                upload = Some(post_file(&address, &headers, &fields, "image", file)?);
                there = picture_there;
                ("image", json!({}))
            }
            Content::File(file) => {
                let address = format!("{HOST}/im/v1/files");
                let fields = [
                    ("file_type", kind_of(&file.name)),
                    ("file_name", file.name.as_str()),
                ];
                upload = Some(post_file(&address, &headers, &fields, "file", file)?);
                ("file", json!({}))
            }
        };
        // Files are known by what is in them: they get another name each time they are uploaded.
        let what = match &message.what {
            Content::Picture(file) | Content::File(file) => {
                format!("{} {}", file.name, hash(&file.bytes))
            }
            _ => sorted(content.clone()),
        };
        let mark = hash(format!("{} {kind} {what}", message.number).as_bytes());
        let kind_of_id = self.keys.ids.name();
        let address = format!("{HOST}/im/v1/messages?receive_id_type={kind_of_id}");
        let token = token.to_owned();
        let make = move |file: &str, to: &[String]| {
            let whom = to.first().map_or("", String::as_str);
            let content = match kind {
                "image" => json!({ "image_key": file }),
                "file" => json!({ "file_key": file }),
                _ => content.clone(),
            };
            // The same message to the same person is sent once within an hour.
            let once = hash(format!("{mark} {whom}").as_bytes());
            let body = json!({
                "receive_id": whom,
                "msg_type": kind,
                "content": content.to_string(),
                "uuid": once.get(..32),
            });
            ask_json(Method::POST, &address, &token, &body)
        };
        post(
            &once(&message.to),
            Post {
                at_once: 1,
                upload,
                file: there,
                make: Box::new(make),
                read: sent,
            },
        )
    }

    fn change(&self, token: &str, ids: &[String], card: &Card) -> Result<Talk<Vec<Missed>>, Error> {
        check_token(token)?;
        check_card(card)?;
        check_ids(ids)?;
        let body = json!({ "content": draw(card).to_string() });
        if body.to_string().len() > 30_000 {
            return Err(Error::BadField("card"));
        }
        let token = token.to_owned();
        let make = move |id: &str| {
            let address = format!("{HOST}/im/v1/messages/{id}");
            ask_json(Method::PATCH, &address, &token, &body)
        };
        each(ids, make, |_, _, answer| judge(answer).map(|_| None))
    }

    fn seen(&self, token: &str, ids: &[String]) -> Result<Talk<Reading>, Error> {
        check_token(token)?;
        check_ids(ids)?;
        let (us, token) = (self.clone(), token.to_owned());
        let page = move |id: &str, page: &str| {
            let mut fields = vec![("page_size", "100")];
            if !page.is_empty() {
                fields.push(("page_token", page));
            }
            let address = us.at(&format!("im/v1/messages/{id}/read_users"), &fields);
            ask_with(Method::GET, &address, &token)
        };
        let next = page.clone();
        let (mut asked, mut pages) = (String::new(), 0);
        each(
            ids,
            move |id| page(id, ""),
            move |out: &mut Reading, id, answer| {
                let value = judge(answer)?;
                let page = read_page(&value, "data", ["items", "page_token"], &asked)?;
                out.people.extend(page.items.iter().map(|one| Seen {
                    person: text(one, "user_id"),
                    how: How::Read,
                }));
                asked = page.next.unwrap_or_default();
                if asked.is_empty() {
                    pages = 0;
                    return Ok(None);
                }
                // A message has one reader, or as many as a group has people.
                pages += 1;
                if pages > 1000 {
                    return Err(endless());
                }
                next(id, &asked).map(Some).map_err(|_| Fault::unclear())
            },
        )
    }

    fn take_back(&self, token: &str, ids: &[String]) -> Result<Talk<Vec<Missed>>, Error> {
        check_token(token)?;
        check_ids(ids)?;
        let token = token.to_owned();
        let make = move |id: &str| {
            let address = format!("{HOST}/im/v1/messages/{id}");
            ask_with(Method::DELETE, &address, &token)
        };
        each(ids, make, |_, _, answer| match judge(answer) {
            // It is gone already.
            Err(Fault { said, .. }) if said.code == "230011" || said.code == "230110" => Ok(None),
            other => other.map(|_| None),
        })
    }

    fn events(&self, sent: &Request<Vec<u8>>, call: &Call) -> Result<Pushed, Error> {
        check_call(call)?;
        let plain = self.open(sent)?;
        let value: Value = serde_json::from_slice(&plain).map_err(|_| Error::Damaged)?;
        let word = some(&value, "header/token").unwrap_or_else(|| text(&value, "token"));
        if !same(&word, &self.keys.push_token) {
            return Err(Error::BadSignature);
        }
        if text(&value, "type") == "url_verification" {
            let answer = json!({ "challenge": text(&value, "challenge") });
            return Ok(Pushed {
                events: Vec::new(),
                reply: reply("application/json", answer.to_string().into_bytes()),
            });
        }
        let fine = reply("application/json", b"{}".to_vec());
        // The older form of events has no head; none of what is read here comes in it.
        let Some(head) = value.get("header") else {
            return Ok(Pushed {
                events: vec![Event {
                    id: some(&value, "uuid").unwrap_or_else(|| hash(&plain)),
                    at: None,
                    what: What::Other(text(&value, "event/type")),
                }],
                reply: fine,
            });
        };
        if text(head, "app_id") != self.keys.app {
            return Err(Error::NotOurs);
        }
        let event = value.get("event").cloned().unwrap_or_default();
        Ok(Pushed {
            events: vec![Event {
                id: some(head, "event_id").unwrap_or_else(|| hash(&plain)),
                at: millis(&text(head, "create_time")),
                what: self.what(&text(head, "event_type"), &event),
            }],
            reply: fine,
        })
    }
}

/// Words as they are: `<at ...>` would call somebody.
fn literal(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    let mut rest = text;
    while let Some((before, after)) = rest.split_once('<') {
        out.push_str(before);
        out.push('<');
        let word = after.trim_start().get(..2);
        if word.is_some_and(|w| w.eq_ignore_ascii_case("at")) {
            out.push('\u{200b}');
        }
        rest = after;
    }
    out.push_str(rest);
    out
}

/// The words of a text with pictures and links in it, line by line.
fn post_words(content: &Value) -> String {
    let mut lines: Vec<String> = some(content, "title").into_iter().collect();
    lines.extend(list(content, "content").iter().map(|line| {
        let parts = line.as_array().map_or(&[][..], Vec::as_slice).iter();
        let words = parts.map(|part| some(part, "text").or_else(|| some(part, "user_name")));
        words.flatten().collect()
    }));
    lines.join("\n")
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The example in their documents.
    #[test]
    fn their_own_example() {
        let secret = from_64("P37w+VZImNgPEO1RBhJ6RtKl7n6zymIbEG1pReEzghk=").unwrap_or_default();
        let (start, rest) = secret.split_at_checked(16).unwrap_or_default();
        let key = digest(&SHA256, b"test key");
        let key = key.as_ref().try_into().unwrap_or(&[0; 32]);
        let plain = decrypt(key, start, rest.to_vec()).and_then(|p| unfill(p, 16));
        assert_eq!(plain.as_deref(), Some(&b"hello world"[..]));
    }
}
