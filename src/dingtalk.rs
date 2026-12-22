//! `DingTalk`, 钉钉: <https://open.dingtalk.com/document/>.

use std::collections::VecDeque;
use std::fmt;

use http::{Method, Request, Response, Uri};
use serde_json::{Value, json};

use crate::error::Error;
use crate::kinds::{
    Back, Call, Card, Colour, Company, Contact, Content, Department, Event, How, Login, Message,
    Missed, Office, Person, Place, Pushed, Reading, Said, Seen, Sent, Standing, State, Talk, Token,
    Turn, What, Why,
};
use crate::seal::Seal;
use crate::wire::{
    Book, Fault, Heard, Post, ask, asked, came_back, check, check_call, check_card, check_code,
    check_login, check_token, contact, each, find, flag, form, hash, is_id, is_token,
    json as read_json, millis, more, must, once, outside, page, phone, post, post_file, post_form,
    post_json, put, reply, request, short, some, text, texts, token, whole,
};

const HOST: &str = "https://oapi.dingtalk.com";
const NEW: &str = "https://api.dingtalk.com/v1.0";

/// The largest picture and file.
const MOST: (usize, usize) = (20 << 20, 20 << 20);

/// The department that is the company itself.
const ROOT: &str = "1";

/// What `DingTalk` knows an app by.
#[derive(Clone, Default)]
pub struct DingTalkKeys {
    /// The app: `Client ID`, once `AppKey`.
    pub app: String,
    /// Its secret: `Client Secret`, once `AppSecret`.
    pub secret: String,
    /// `AgentId`, in whose name messages are sent.
    pub agent: u64,
    /// The company: `CorpId`. If it is there, only its people can log in.
    pub corp: String,
    /// Token of what is pushed to us; empty if nothing is.
    pub push_token: String,
    /// AES key of what is pushed to us; empty if nothing is.
    pub push_key: String,
}

impl fmt::Debug for DingTalkKeys {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("DingTalkKeys").finish_non_exhaustive()
    }
}

/// `DingTalk`, 钉钉. Make it once and keep it.
#[derive(Clone)]
pub struct DingTalk {
    keys: DingTalkKeys,
    seal: Option<Seal>,
}

impl fmt::Debug for DingTalk {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "DingTalk({})", self.keys.app)
    }
}

impl DingTalk {
    /// Checks the form of the keys; whether they are right only `DingTalk` knows.
    pub fn new(keys: &DingTalkKeys) -> Result<Self, Error> {
        if !is_id(&keys.app) {
            return Err(Error::BadKey("app"));
        }
        if !is_id(&keys.secret) {
            return Err(Error::BadKey("secret"));
        }
        if keys.agent == 0 {
            return Err(Error::BadKey("agent"));
        }
        if !keys.corp.is_empty() && !is_id(&keys.corp) {
            return Err(Error::BadKey("corp"));
        }
        let seal = if keys.push_token.is_empty() && keys.push_key.is_empty() {
            None
        } else {
            Some(Seal::new(&keys.push_key, &keys.push_token, &keys.app)?)
        };
        Ok(Self {
            keys: keys.clone(),
            seal,
        })
    }

    /// The body of a message; `None` if it is too long.
    fn body(&self, what: &Content) -> Option<Value> {
        let text = match what {
            Content::Text(text) => json!({ "msgtype": "text", "text": { "content": text } }),
            Content::Picture(_) => json!({ "msgtype": "image", "image": {} }),
            Content::File(_) => json!({ "msgtype": "file", "file": {} }),
            Content::Card(card) => {
                // The words give way until all of it fits.
                let mut most = card.text.chars().count();
                loop {
                    let body = oa(card, most);
                    let over = body.to_string().len().saturating_sub(LONGEST);
                    if over == 0 || most == 0 {
                        break body;
                    }
                    most = most.saturating_sub(over.div_ceil(4));
                }
            }
        };
        (text.to_string().len() <= LONGEST).then_some(text)
    }
}

/// How long a message may be, with everything around it.
const LONGEST: usize = 2048;

fn oa(card: &Card, most: usize) -> Value {
    let rows = card.rows.iter().take(6);
    let rows: Vec<Value> = rows
        .map(|(name, value)| json!({ "key": format!("{name}: "), "value": value }))
        .collect();
    let mut body = json!({
        "title": short(&card.title, 50),
        "form": rows,
    });
    if most > 0 && !card.text.trim().is_empty() {
        put(&mut body, "content", short(&card.text, most));
    }
    let mut oa = json!({
        "message_url": card.link,
        "pc_message_url": card.link,
        "head": { "bgcolor": "FF1677FF", "text": short(&card.title, 20) },
        "body": body,
    });
    if let Some(state) = &card.state {
        let bar = json!({
            "status_value": short(&state.text, 64),
            "status_bg": colour(state.colour),
        });
        put(&mut oa, "status_bar", bar);
    }
    json!({ "msgtype": "oa", "oa": oa })
}

fn colour(colour: Colour) -> &'static str {
    match colour {
        Colour::Grey => "0xFF8C8C8C",
        Colour::Orange => "0xFFFA8C16",
        Colour::Green => "0xFF52C41A",
        Colour::Red => "0xFFF5222D",
    }
}

fn at(path: &str, token: &str) -> String {
    format!("{HOST}/{path}?{}", form([("access_token", token)]))
}

/// Answers of the old addresses: `errcode`.
fn judge(answer: &Response<Vec<u8>>) -> Heard<Value> {
    let value = read_json(answer)?;
    let mut code = text(&value, "errcode");
    let mut words = text(&value, "errmsg");
    if code == "88" && some(&value, "sub_code").is_some() {
        code = text(&value, "sub_code");
        words = text(&value, "sub_msg");
    }
    let why = match code.as_str() {
        "0" => return Ok(value),
        "" => return Err(Fault::unclear()),
        "-1" | "500" => None,
        "40001" | "40014" | "41001" | "42001" => Some(Why::Token),
        "40029" | "40078" | "40102" | "42003" | "42008" => Some(Why::Code),
        "45009" => Some(Why::Often),
        limit if limit.len() == 5 && limit.starts_with("900") => Some(Why::Often),
        "33012" | "40104" | "50002" | "60003" | "60121" => Some(Why::NotFound),
        "40056" | "40089" | "41030" | "50004" | "60011" | "60020" => Some(Why::Rights),
        _ => Some(Why::Wrong),
    };
    Err(Fault {
        why,
        said: Said { code, text: words },
    })
}

/// Answers of the new addresses: `code` in words, if something is wrong.
fn judge_new(answer: &Response<Vec<u8>>) -> Heard<Value> {
    let value = read_json(answer)?;
    let status = answer.status().as_u16();
    let code = text(&value, "code");
    if status == 200 && code.is_empty() {
        return Ok(value);
    }
    let has = |part: &str| code.contains(part);
    let why = if status == 429 || has("QpsLimit") || has("Throttling") {
        Why::Often
    } else if has("InvalidAuthentication") {
        Why::Token
    } else if has("invalidClientId") || status == 401 || status == 403 {
        Why::Rights
    } else if status == 404 {
        Why::NotFound
    } else {
        Why::Wrong
    };
    Err(Fault {
        why: Some(why),
        said: Said {
            code,
            text: text(&value, "message"),
        },
    })
}

fn person(value: &Value) -> Person {
    let mut departments = texts(value, "dept_id_list");
    departments.retain(|d| d != ROOT);
    Person {
        id: text(value, "userid"),
        union: some(value, "unionid"),
        name: some(value, "name"),
        phone: phone(some(value, "mobile"), &text(value, "state_code")),
        email: some(value, "org_email").or_else(|| some(value, "email")),
        number: some(value, "job_number"),
        title: some(value, "title"),
        picture: some(value, "avatar"),
        departments,
        boss: some(value, "manager_userid"),
        standing: if value.get("active").is_some() && !flag(value, "active") {
            Standing::Waiting
        } else {
            Standing::Active
        },
    }
}

fn uploaded(answer: &Response<Vec<u8>>) -> Heard<String> {
    some(&judge(answer)?, "media_id").ok_or_else(Fault::unclear)
}

fn sent(answer: &Response<Vec<u8>>, _: &[String]) -> Heard<(String, Vec<Missed>)> {
    let value = judge(answer)?;
    let id = some(&value, "task_id").ok_or_else(Fault::unclear)?;
    Ok((id, Vec::new()))
}

/// What a department answers that is not there any more: nobody, or none.
fn gone(people: bool) -> Value {
    if people {
        json!({ "result": { "has_more": false, "list": [] } })
    } else {
        json!({ "result": [] })
    }
}

/// What is asked next when somebody logs in.
enum Step {
    /// A token of the person.
    Theirs,
    /// Who the person is anywhere.
    Union,
    /// Who the person is in the company.
    Ours,
    /// All of it at once, inside of `DingTalk`.
    Inside,
}

impl Office for DingTalk {
    fn token(&self) -> Result<Talk<Token>, Error> {
        let body = json!({ "appKey": self.keys.app, "appSecret": self.keys.secret });
        let request = post_json(&format!("{NEW}/oauth2/accessToken"), &body)?;
        Ok(ask(request, |answer| {
            token(&judge_new(answer)?, "accessToken", "expireIn")
        }))
    }

    fn login_page(&self, back: &str, state: &str, place: Place) -> Result<String, Error> {
        check_login(back, state)?;
        if place == Place::Inside {
            // There a script in the page gets the code.
            return Err(Error::NotOffered("login_page"));
        }
        let scope = if self.keys.corp.is_empty() {
            "openid"
        } else {
            "openid corpid"
        };
        let mut fields = vec![
            ("redirect_uri", back),
            ("response_type", "code"),
            ("client_id", self.keys.app.as_str()),
            ("scope", scope),
            ("state", state),
            ("prompt", "consent"),
        ];
        if !self.keys.corp.is_empty() {
            fields.push(("corpId", self.keys.corp.as_str()));
        }
        Ok(format!(
            "https://login.dingtalk.com/oauth2/auth?{}",
            form(fields)
        ))
    }

    fn came_back(&self, address: &Uri) -> Result<Back, Error> {
        came_back(address, &["authCode", "code"], "error")
    }

    fn who(&self, ours: &str, login: &Login) -> Result<Talk<Person>, Error> {
        check_token(ours)?;
        check_code(&login.code)?;
        let (first, mut step) = match login.place {
            Place::Inside => {
                let address = at("topapi/v2/user/getuserinfo", ours);
                let request = post_form(&address, &[("code", login.code.as_str())])?;
                (request, Step::Inside)
            }
            Place::Browser => {
                let body = json!({
                    "clientId": self.keys.app,
                    "clientSecret": self.keys.secret,
                    "code": login.code,
                    "grantType": "authorization_code",
                });
                let address = format!("{NEW}/oauth2/userAccessToken");
                (post_json(&address, &body)?, Step::Theirs)
            }
        };
        let member = at("topapi/user/getbyunionid", ours);
        let corp = self.keys.corp.clone();
        let mut known = Person::default();
        Ok(Talk::new(first, move |answer| {
            let mut next = || -> Heard<Turn<Person>> {
                match step {
                    Step::Theirs => {
                        let value = judge_new(answer).map_err(|mut fault| {
                            // What is left is that the code is not good.
                            if fault.why == Some(Why::Wrong) {
                                fault.why = Some(Why::Code);
                            }
                            fault
                        })?;
                        let chosen = text(&value, "corpId");
                        if !corp.is_empty() && !chosen.is_empty() && chosen != corp {
                            return Ok(outside());
                        }
                        let theirs = some(&value, "accessToken")
                            .filter(|t| is_token(t))
                            .ok_or_else(Fault::unclear)?;
                        step = Step::Union;
                        let headers = [("x-acs-dingtalk-access-token", theirs.as_str())];
                        let address = format!("{NEW}/contact/users/me");
                        Ok(more(request(Method::GET, &address, &headers, Vec::new())))
                    }
                    Step::Union => {
                        let value = judge_new(answer)?;
                        let union = some(&value, "unionId").ok_or_else(Fault::unclear)?;
                        known = Person {
                            name: some(&value, "nick"),
                            phone: phone(some(&value, "mobile"), &text(&value, "stateCode")),
                            email: some(&value, "email"),
                            picture: some(&value, "avatarUrl"),
                            ..Person::default()
                        };
                        step = Step::Ours;
                        let request = post_form(&member, &[("unionid", union.as_str())]);
                        known.union = Some(union);
                        Ok(more(request))
                    }
                    Step::Ours => {
                        let value = match judge(answer) {
                            Err(Fault {
                                why: Some(Why::NotFound),
                                ..
                            }) => return Ok(outside()),
                            other => other?,
                        };
                        if whole(&value, "result/contact_type") == Some(1) {
                            return Ok(outside());
                        }
                        known.id = some(&value, "result/userid").ok_or_else(Fault::unclear)?;
                        Ok(Turn::Done(std::mem::take(&mut known)))
                    }
                    Step::Inside => {
                        let value = judge(answer)?;
                        Ok(Turn::Done(Person {
                            id: some(&value, "result/userid").ok_or_else(Fault::unclear)?,
                            union: some(&value, "result/unionid"),
                            name: some(&value, "result/name"),
                            ..Person::default()
                        }))
                    }
                }
            };
            next().unwrap_or_else(Fault::turn)
        }))
    }

    fn company(&self, token: &str, most: usize) -> Result<Talk<Company>, Error> {
        check_token(token)?;
        let under = at("topapi/v2/department/listsub", token);
        let within = at("topapi/v2/user/list", token);
        let below = move |id: &str| post_form(&under, &[("dept_id", id)]);
        let people = move |id: &str, from: &str| {
            let fields = [("dept_id", id), ("cursor", from), ("size", "100")];
            post_form(&within, &fields)
        };
        let first = below(ROOT)?;
        let mut book = Book::new(most);
        // Departments whose own departments are still to be asked for, and all there are.
        let mut open: VecDeque<String> = VecDeque::new();
        let mut all: VecDeque<String> = VecDeque::from([ROOT.to_owned()]);
        let mut now: Option<String> = None;
        let mut asked = String::new();
        Ok(Talk::new(first, move |answer| {
            let mut next = || -> Heard<Turn<Company>> {
                let value = match judge(answer) {
                    // Closed since the list was made: nobody is in it any more.
                    Err(fault) if fault.is(Why::NotFound) && now.as_deref() != Some(ROOT) => {
                        gone(now.is_some())
                    }
                    other => other?,
                };
                if let Some(id) = &now {
                    let before = book.count();
                    let page = page(&value, "result", ["list", "next_cursor"], &asked)?;
                    for one in page.items {
                        let one_person = person(one);
                        if flag(one, "leader") {
                            book.lead(id, &one_person.id);
                        }
                        book.person(one_person)?;
                    }
                    if let Some(next) = page.next {
                        book.turned(before)?;
                        asked = next;
                        return Ok(more(people(id, &asked)));
                    }
                } else {
                    for one in must(&value, "result")? {
                        let one = Department {
                            id: text(one, "dept_id"),
                            name: text(one, "name"),
                            parent: some(one, "parent_id").filter(|p| p != ROOT),
                            leads: Vec::new(),
                        };
                        let id = one.id.clone();
                        if book.department(one)? {
                            open.push_back(id.clone());
                            all.push_back(id);
                        }
                    }
                    if let Some(id) = open.pop_front() {
                        return Ok(more(below(&id)));
                    }
                }
                now = all.pop_front();
                "0".clone_into(&mut asked);
                Ok(match &now {
                    Some(id) => more(people(id, &asked)),
                    None => Turn::Done(book.close()),
                })
            };
            next().unwrap_or_else(Fault::turn)
        }))
    }

    fn person(&self, token: &str, id: &str) -> Result<Talk<Option<Person>>, Error> {
        check_token(token)?;
        if !is_id(id) {
            return Err(Error::BadField("id"));
        }
        let request = post_form(&at("topapi/v2/user/get", token), &[("userid", id)])?;
        Ok(ask(request, |answer| match judge(answer) {
            Ok(value) => {
                let one = value.get("result").map(person);
                one.filter(|p| !p.id.is_empty())
                    .map(Some)
                    .ok_or_else(Fault::unclear)
            }
            Err(Fault {
                why: Some(Why::NotFound),
                ..
            }) => Ok(None),
            Err(fault) => Err(fault),
        }))
    }

    fn find(&self, token: &str, by: &Contact) -> Result<Talk<Option<String>>, Error> {
        check_token(token)?;
        if matches!(by, Contact::Email(_)) {
            return Err(Error::NotOffered("email"));
        }
        let bare = contact(by)?;
        let request = post_form(
            &at("topapi/v2/user/getbymobile", token),
            &[("mobile", bare.as_str())],
        )?;
        Ok(ask(request, |answer| match judge(answer) {
            Ok(value) => Ok(some(&value, "result/userid")),
            Err(Fault {
                why: Some(Why::NotFound),
                ..
            }) => Ok(None),
            Err(fault) => Err(fault),
        }))
    }

    fn send(&self, token: &str, message: &Message) -> Result<Talk<Sent>, Error> {
        check_token(token)?;
        check(message, MOST)?;
        let body = self
            .body(&message.what)
            .ok_or(Error::BadField(match message.what {
                Content::Card(_) => "card",
                _ => "text",
            }))?;
        let (kind, file) = match &message.what {
            Content::Picture(file) => ("image", Some(file)),
            Content::File(file) => ("file", Some(file)),
            _ => ("", None),
        };
        let upload = match file {
            Some(file) => {
                let address = format!("{}&type={kind}", at("media/upload", token));
                Some(post_file(&address, &[], &[("type", kind)], "media", file)?)
            }
            None => None,
        };
        let stateful = matches!(&message.what, Content::Card(card) if card.state.is_some());
        let address = at("topapi/message/corpconversation/asyncsend_v2", token);
        let agent = self.keys.agent.to_string();
        let make = move |file: &str, to: &[String]| {
            let mut body = body.clone();
            if !file.is_empty() {
                put(&mut body, &format!("{kind}/media_id"), file);
            }
            let fields = [
                ("agent_id", agent.as_str()),
                ("userid_list", &to.join(",")),
                ("to_all_user", "false"),
                ("msg", &body.to_string()),
            ];
            post_form(&address, &fields)
        };
        post(
            &once(&message.to),
            Post {
                // A state can be shown to five at once.
                at_once: if stateful { 5 } else { 100 },
                upload,
                file: uploaded,
                make: Box::new(make),
                read: sent,
            },
        )
    }

    fn change(&self, token: &str, ids: &[String], card: &Card) -> Result<Talk<Vec<Missed>>, Error> {
        check_token(token)?;
        check_card(card)?;
        let State { text, colour: tone } = card.state.clone().ok_or(Error::BadField("state"))?;
        let address = at("topapi/message/corpconversation/status_bar/update", token);
        let agent = self.keys.agent.to_string();
        let make = move |id: &str| {
            let fields = [
                ("agent_id", agent.as_str()),
                ("task_id", id),
                ("status_value", &short(&text, 64)),
                ("status_bg", colour(tone)),
            ];
            post_form(&address, &fields)
        };
        each(ids, make, |_, _, answer| judge(answer).map(|_| None))
    }

    fn seen(&self, token: &str, ids: &[String]) -> Result<Talk<Reading>, Error> {
        check_token(token)?;
        let address = at("topapi/message/corpconversation/getsendresult", token);
        let agent = self.keys.agent.to_string();
        let make =
            move |id: &str| post_form(&address, &[("agent_id", agent.as_str()), ("task_id", id)]);
        each(ids, make, |out: &mut Reading, _, answer| {
            let value = judge(answer)?;
            if !find(&value, "send_result").is_some_and(Value::is_object) {
                return Err(Fault::unclear());
            }
            for (name, how) in [
                ("read_user_id_list", How::Read),
                ("unread_user_id_list", How::Unread),
                ("invalid_user_id_list", How::Missed(Why::NotFound)),
                ("forbidden_user_id_list", How::Missed(Why::Often)),
                ("failed_user_id_list", How::Missed(Why::Wrong)),
            ] {
                let people = texts(&value, &format!("send_result/{name}"));
                out.people
                    .extend(people.into_iter().map(|person| Seen { person, how }));
            }
            Ok(None)
        })
    }

    fn take_back(&self, token: &str, ids: &[String]) -> Result<Talk<Vec<Missed>>, Error> {
        check_token(token)?;
        let address = at("topapi/message/corpconversation/recall", token);
        let agent = self.keys.agent.to_string();
        let make = move |id: &str| {
            post_form(
                &address,
                &[("agent_id", agent.as_str()), ("msg_task_id", id)],
            )
        };
        each(ids, make, |_, _, answer| judge(answer).map(|_| None))
    }

    fn events(&self, sent: &Request<Vec<u8>>, call: &Call) -> Result<Pushed, Error> {
        check_call(call)?;
        let seal = self.seal.as_ref().ok_or(Error::BadKey("push_key"))?;
        let part = |name| asked(sent.uri(), name);
        let signature = Some(part("msg_signature"))
            .filter(|s| !s.is_empty())
            .unwrap_or_else(|| part("signature"));
        let body: Value = serde_json::from_slice(sent.body()).map_err(|_| Error::Damaged)?;
        let text = seal.open(
            &signature,
            &part("timestamp"),
            &part("nonce"),
            &crate::wire::text(&body, "encrypt"),
        )?;
        let time = call.now.as_millisecond().to_string();
        let (secret, signature) = seal.close("success", &time, &call.random)?;
        let answer = json!({
            "msg_signature": signature,
            "timeStamp": time,
            "nonce": call.random,
            "encrypt": secret,
        });
        Ok(Pushed {
            events: events(&text)?,
            reply: reply("application/json", answer.to_string().into_bytes()),
        })
    }
}

fn events(words: &str) -> Result<Vec<Event>, Error> {
    let value: Value = serde_json::from_str(words).map_err(|_| Error::Damaged)?;
    // Their documents write the same names with a large first letter and with a small one.
    let either = |large: &'static str, small: &'static str| {
        if value.get(large).is_some() {
            large
        } else {
            small
        }
    };
    let kind = some(&value, either("EventType", "eventType")).ok_or(Error::Damaged)?;
    if kind.starts_with("check_") {
        return Ok(Vec::new());
    }
    let id = some(&value, either("EventId", "eventId"));
    let id = id.unwrap_or_else(|| hash(words.as_bytes()));
    let at = millis(&text(&value, either("TimeStamp", "timeStamp")));
    let whom = either("UserId", "userId");
    let mut people = texts(&value, whom);
    people.extend(some(&value, whom));
    people.retain(|p| !p.trim().is_empty());
    let what: Vec<What> = match kind.as_str() {
        // It does not say who.
        about if about.starts_with("user_") && people.is_empty() => vec![What::Other(kind)],
        "user_add_org" | "user_modify_org" | "user_active_org" => {
            people.into_iter().map(What::Person).collect()
        }
        "user_leave_org" => people.into_iter().map(What::PersonGone).collect(),
        "org_dept_create" | "org_dept_modify" | "org_dept_remove" => vec![What::Departments],
        _ => vec![What::Other(kind)],
    };
    let several = what.len() > 1;
    let what = what.into_iter().enumerate();
    Ok(what
        .map(|(n, what)| Event {
            id: if several {
                format!("{id}-{n}")
            } else {
                id.clone()
            },
            at,
            what,
        })
        .collect())
}
