//! Requests put together, answers taken apart, and what is alike with every office.

use std::collections::{BTreeMap, VecDeque};

use aws_lc_rs::digest::{SHA256, digest};
use base64::Engine;
use base64::engine::general_purpose::STANDARD;
use http::{HeaderMap, HeaderValue, Method, Request, Response, Uri};
use jiff::Timestamp;
use serde_json::Value;

use crate::error::Error;
use crate::kinds::{
    Back, Call, Card, Company, Contact, Content, Department, File, Message, Missed, Person, Said,
    Sent, Step, Talk, Turn, Why,
};

/// What we call ourselves.
const AGENT: &str = concat!("workchat/", env!("CARGO_PKG_VERSION"));

/// Headers with a token in them.
const SECRET: [&str; 2] = ["authorization", "x-acs-dingtalk-access-token"];

/// The most people one message goes to.
const MOST: usize = 10_000;

/// An answer that is not what was hoped for. No `why`: nobody knows whether it was done.
#[derive(Debug)]
pub(crate) struct Fault {
    pub why: Option<Why>,
    pub said: Said,
}

impl Fault {
    pub(crate) fn turn<T>(self) -> Turn<T> {
        match self.why {
            Some(why) => Turn::Refused(why, self.said),
            None => Turn::Unknown(self.said),
        }
    }

    /// The answer has the right form, but not what was asked for.
    pub(crate) fn unclear() -> Self {
        Self::no("unclear", "the answer lacks what was asked for")
    }

    /// One of our own that says nothing about what was done.
    fn no(code: &str, text: &str) -> Self {
        Self {
            why: None,
            said: Said {
                code: code.to_owned(),
                text: text.to_owned(),
            },
        }
    }

    pub(crate) fn is(&self, why: Why) -> bool {
        self.why == Some(why)
    }

    fn missed(&self, id: String) -> Missed {
        Missed {
            id,
            why: self.why.unwrap_or(Why::Unsure),
            said: self.said.clone(),
        }
    }
}

pub(crate) type Heard<T> = Result<T, Fault>;

/// What an office says, read as JSON. What is not JSON says nothing about what was done.
pub(crate) fn json(answer: &Response<Vec<u8>>) -> Heard<Value> {
    let status = answer.status().as_u16();
    let value = serde_json::from_slice::<Value>(answer.body()).ok();
    let value = value.filter(Value::is_object);
    if status < 500
        && let Some(value) = value
    {
        return Ok(value);
    }
    // An office in trouble may still say what it is.
    let first = |names: &[&str]| names.iter().find_map(|n| some(value.as_ref()?, n));
    let said = Said {
        code: first(&["errcode", "code"]).unwrap_or_else(|| status.to_string()),
        text: first(&["errmsg", "msg", "message"])
            .unwrap_or_else(|| "no JSON in the answer".to_owned()),
    };
    let why = match status {
        429 => Some(Why::Often),
        // Too large: it will not be smaller the next time.
        413 | 414 | 431 => Some(Why::Wrong),
        _ => None,
    };
    Err(Fault { why, said })
}

/// The next request, or an end if it cannot be made of what the office said.
pub(crate) fn more<T>(request: Result<Request<Vec<u8>>, Error>) -> Turn<T> {
    match request {
        Ok(request) => Turn::More(request),
        Err(_) => Fault::unclear().turn(),
    }
}

/// Whoever logs in is not one of the company.
pub(crate) fn outside<T>() -> Turn<T> {
    let said = Said {
        code: "outside".to_owned(),
        text: "not one of the company".to_owned(),
    };
    Turn::Refused(Why::Outside, said)
}

/// One question, one answer.
pub(crate) fn ask<T>(
    request: Request<Vec<u8>>,
    read: impl Fn(&Response<Vec<u8>>) -> Heard<T> + Send + 'static,
) -> Talk<T> {
    Talk::new(request, move |answer| match read(answer) {
        Ok(done) => Turn::Done(done),
        Err(fault) => fault.turn(),
    })
}

/// What comes of a question about one of several: nothing more, or another request about it.
pub(crate) type Next = Option<Request<Vec<u8>>>;

/// What the same question about several gives.
pub(crate) trait Several: Default + Send + 'static {
    fn miss(&mut self, one: Missed);
}

impl Several for Vec<Missed> {
    fn miss(&mut self, one: Missed) {
        self.push(one);
    }
}

impl Several for crate::kinds::Reading {
    fn miss(&mut self, one: Missed) {
        self.missed.push(one);
    }
}

/// The same question about each of `ids`. What is refused for one of them only is kept, and it
/// goes on with the others.
pub(crate) fn each<T: Several>(
    ids: &[String],
    make: impl Fn(&str) -> Result<Request<Vec<u8>>, Error> + Send + 'static,
    mut read: impl FnMut(&mut T, &str, &Response<Vec<u8>>) -> Heard<Next> + Send + 'static,
) -> Result<Talk<T>, Error> {
    let mut left: VecDeque<String> = once(ids).into();
    let mut now = left.pop_front().ok_or(Error::BadField("ids"))?;
    if ids.iter().any(|id| !is_id(id)) {
        return Err(Error::BadField("ids"));
    }
    let first = make(&now)?;
    let mut out = T::default();
    Ok(Talk::new(first, move |answer| {
        match read(&mut out, &now, answer) {
            Ok(Some(request)) => return Turn::More(request),
            Ok(None) => {}
            Err(fault) if fault.is(Why::NotFound) || fault.is(Why::Wrong) => {
                out.miss(fault.missed(now.clone()));
            }
            Err(fault) => return fault.turn(),
        }
        match left.pop_front() {
            Some(next) => {
                now = next;
                more(make(&now))
            }
            None => Turn::Done(std::mem::take(&mut out)),
        }
    }))
}

/// How a message is sent by one office.
pub(crate) struct Post {
    /// How many people go into one request.
    pub at_once: usize,
    /// The request that brings the file there, if there is one.
    pub upload: Option<Request<Vec<u8>>>,
    /// What the file is called there.
    pub file: fn(&Response<Vec<u8>>) -> Heard<String>,
    /// The message to some people, with the file.
    #[expect(clippy::type_complexity, reason = "it stands only here")]
    pub make: Box<dyn Fn(&str, &[String]) -> Result<Request<Vec<u8>>, Error> + Send>,
    /// What came of it: the id, and who does not get it.
    #[expect(clippy::type_complexity, reason = "it stands only here")]
    pub read: fn(&Response<Vec<u8>>, &[String]) -> Heard<(String, Vec<Missed>)>,
}

/// A message on its way.
struct Posting {
    post: Post,
    /// Whether the file is not there yet.
    waits: bool,
    /// What the file is called there.
    there: String,
    /// Who the request is for, and who comes after them.
    now: Vec<String>,
    left: VecDeque<Vec<String>>,
    out: Sent,
    /// How often it was wrong while nobody had it, and what was said.
    wrong: usize,
    said: Said,
}

/// Sends a message to people in as many requests as it takes.
pub(crate) fn post(to: &[String], mut post: Post) -> Result<Talk<Sent>, Error> {
    let mut left: VecDeque<Vec<String>> = to.chunks(post.at_once).map(<[String]>::to_vec).collect();
    let now = left.pop_front().ok_or(Error::BadField("to"))?;
    let upload = post.upload.take();
    let waits = upload.is_some();
    let first = match upload {
        Some(request) => request,
        None => (post.make)("", &now)?,
    };
    let posting = Posting {
        post,
        waits,
        there: String::new(),
        now,
        left,
        out: Sent::default(),
        wrong: 0,
        said: Said::default(),
    };
    Ok(Talk::with(first, posting))
}

impl Posting {
    /// Everybody who was not reached yet, for this reason.
    fn rest(&mut self, fault: &Fault) {
        let now = std::mem::take(&mut self.now);
        let all = now.into_iter().chain(self.left.drain(..).flatten());
        self.out.missed.extend(all.map(|p| fault.missed(p)));
    }
}

impl Step<Sent> for Posting {
    fn hear(&mut self, answer: &Response<Vec<u8>>) -> Turn<Sent> {
        if self.waits {
            return match (self.post.file)(answer) {
                Ok(name) => {
                    self.waits = false;
                    self.there = name;
                    more((self.post.make)(&self.there, &self.now))
                }
                Err(fault) => fault.turn(),
            };
        }
        match (self.post.read)(answer, &self.now) {
            Ok((id, missed)) => {
                if !id.is_empty() {
                    self.out.ids.push(id);
                }
                self.out.missed.extend(missed);
            }
            // It cannot be given to these; to the others it may be.
            Err(fault) if fault.is(Why::NotFound) || fault.is(Why::Wrong) => {
                let these = std::mem::take(&mut self.now);
                let these = these.into_iter().map(|p| fault.missed(p));
                self.out.missed.extend(these);
                if fault.is(Why::Wrong) && self.out.ids.is_empty() {
                    self.wrong += 1;
                    self.said = fault.said;
                }
            }
            // Some have it already: that must not be lost, so say who does not.
            Err(fault)
                if fault.why.is_some() && !fault.is(Why::Often) && !self.out.ids.is_empty() =>
            {
                self.rest(&fault);
                return Turn::Done(std::mem::take(&mut self.out));
            }
            Err(fault) => return fault.turn(),
        }
        // Wrong for everybody: it is the message.
        let nobody = self.out.ids.is_empty() && self.wrong > 0;
        if nobody && (self.wrong == 3 || self.left.is_empty()) {
            return Turn::Refused(Why::Wrong, std::mem::take(&mut self.said));
        }
        match self.left.pop_front() {
            Some(next) => {
                self.now = next;
                more((self.post.make)(&self.there, &self.now))
            }
            None => Turn::Done(std::mem::take(&mut self.out)),
        }
    }

    fn give_up(&mut self) -> Option<Sent> {
        let fault = |why| Fault {
            why: Some(why),
            said: Said::default(),
        };
        if !self.waits {
            let now = std::mem::take(&mut self.now).into_iter();
            let unsure = now.map(|p| fault(Why::Unsure).missed(p));
            self.out.missed.extend(unsure);
        }
        self.rest(&fault(Why::Untried));
        Some(std::mem::take(&mut self.out))
    }
}

/// A list that comes in pages.
pub(crate) struct Page<'a> {
    pub items: &'a [Value],
    /// What to ask for the next one with, if there is one.
    pub next: Option<String>,
}

/// Reads one page of a list. The list may be missing if it is empty, but only if the office says that it is the last one: otherwise people would seem to have left.
pub(crate) fn page<'a>(
    value: &'a Value,
    under: &str,
    [items, next]: [&str; 2],
    asked: &str,
) -> Heard<Page<'a>> {
    let inside = find(value, under).ok_or_else(Fault::unclear)?;
    let there = find(inside, items).is_some_and(Value::is_array);
    let more = flag(inside, "has_more");
    if !there && (more || inside.get("has_more").is_none()) {
        return Err(Fault::unclear());
    }
    let next = if more {
        Some(some(inside, next).ok_or_else(Fault::unclear)?)
    } else {
        None
    };
    // The same page again and again: that would never end.
    if next.as_deref().is_some_and(|n| n == asked) {
        return Err(endless());
    }
    Ok(Page {
        items: list(inside, items),
        next,
    })
}

/// A list the office gives no end to.
pub(crate) fn endless() -> Fault {
    Fault::no("endless", "the list does not come to an end")
}

/// The items of a list that has to be there.
pub(crate) fn must<'a>(value: &'a Value, path: &str) -> Heard<&'a [Value]> {
    let list = find(value, path).and_then(Value::as_array);
    list.map(Vec::as_slice).ok_or_else(Fault::unclear)
}

/// Everybody and every department, each once however often they are named.
#[derive(Default)]
pub(crate) struct Book {
    departments: BTreeMap<String, Department>,
    people: BTreeMap<String, Person>,
    most: usize,
    /// Pages that brought nothing new.
    empty: usize,
}

/// How many pages that bring nothing new are borne.
const EMPTY: usize = 10_000;

impl Book {
    pub(crate) fn new(most: usize) -> Self {
        Self {
            most,
            ..Self::default()
        }
    }

    /// Whether it was not in there yet.
    pub(crate) fn department(&mut self, one: Department) -> Heard<bool> {
        let new = !one.id.is_empty() && !self.departments.contains_key(&one.id);
        if new {
            self.departments.insert(one.id.clone(), one);
        }
        self.room().map(|()| new)
    }

    pub(crate) fn person(&mut self, one: Person) -> Heard<()> {
        if one.id.is_empty() {
            return Err(Fault::unclear());
        }
        self.people.entry(one.id.clone()).or_insert(one);
        self.room()
    }

    pub(crate) fn lead(&mut self, department: &str, person: &str) {
        if let Some(one) = self.departments.get_mut(department)
            && !one.leads.iter().any(|p| p == person)
        {
            one.leads.push(person.to_owned());
        }
    }

    /// How many are in there.
    pub(crate) fn count(&self) -> usize {
        self.departments.len() + self.people.len()
    }

    /// Says how many there were before a page that is not the last: one that brings nobody is
    /// borne, but not without end.
    pub(crate) fn turned(&mut self, before: usize) -> Heard<()> {
        if self.count() == before {
            self.empty += 1;
        }
        if self.empty > EMPTY {
            Err(endless())
        } else {
            Ok(())
        }
    }

    pub(crate) fn close(&mut self) -> Company {
        // Only what is there may be named, and nothing may be above itself.
        let mut parents: BTreeMap<String, String> = BTreeMap::new();
        for (id, one) in &mut self.departments {
            let Some(parent) = one.parent.take() else {
                continue;
            };
            let mut above = Some(&parent);
            while let Some(next) = above.filter(|n| *n != id) {
                above = parents.get(next);
            }
            if above.is_none() {
                parents.insert(id.clone(), parent);
            }
        }
        for (id, parent) in parents {
            if self.departments.contains_key(&parent)
                && let Some(one) = self.departments.get_mut(&id)
            {
                one.parent = Some(parent);
            }
        }
        for one in self.people.values_mut() {
            one.departments.retain(|d| self.departments.contains_key(d));
        }
        Company {
            departments: std::mem::take(&mut self.departments)
                .into_values()
                .collect(),
            people: std::mem::take(&mut self.people).into_values().collect(),
        }
    }

    fn room(&self) -> Heard<()> {
        if self.count() > self.most {
            return Err(Fault {
                why: Some(Why::Many),
                said: Said {
                    code: "many".to_owned(),
                    text: format!("more than {}", self.most),
                },
            });
        }
        Ok(())
    }
}

pub(crate) fn request(
    method: Method,
    address: &str,
    headers: &[(&'static str, &str)],
    body: Vec<u8>,
) -> Result<Request<Vec<u8>>, Error> {
    let mut out = Request::builder()
        .method(method)
        .uri(address)
        .header("accept", "application/json")
        .header("user-agent", AGENT);
    for (name, value) in headers {
        let mut value = HeaderValue::from_str(value).map_err(|_| Error::BadField("token"))?;
        // So that it is not shown when somebody prints the request.
        value.set_sensitive(SECRET.contains(name));
        out = out.header(*name, value);
    }
    out.body(body).map_err(|_| Error::BadField("address"))
}

pub(crate) fn get(address: &str) -> Result<Request<Vec<u8>>, Error> {
    request(Method::GET, address, &[], Vec::new())
}

pub(crate) fn post_json(address: &str, body: &Value) -> Result<Request<Vec<u8>>, Error> {
    let headers = [("content-type", "application/json; charset=utf-8")];
    request(
        Method::POST,
        address,
        &headers,
        body.to_string().into_bytes(),
    )
}

pub(crate) fn post_form(address: &str, fields: &[(&str, &str)]) -> Result<Request<Vec<u8>>, Error> {
    let headers = [("content-type", "application/x-www-form-urlencoded")];
    let body = form(fields.iter().copied()).into_bytes();
    request(Method::POST, address, &headers, body)
}

/// A file with some fields, as a browser would send it.
pub(crate) fn post_file(
    address: &str,
    headers: &[(&'static str, &str)],
    fields: &[(&str, &str)],
    name: &str,
    file: &File,
) -> Result<Request<Vec<u8>>, Error> {
    // What the file hashes to does not stand in the file.
    let border = hex(digest(&SHA256, &file.bytes).as_ref());
    let mut body = Vec::with_capacity(file.bytes.len() + 1024);
    for (field, value) in fields {
        body.extend_from_slice(
            format!(
                "--{border}\r\nContent-Disposition: form-data; name=\"{field}\"\r\n\r\n{value}\r\n"
            )
            .as_bytes(),
        );
    }
    let shown = &file.name;
    body.extend_from_slice(
        format!(
            "--{border}\r\nContent-Disposition: form-data; name=\"{name}\"; filename=\"{shown}\"\r\n\
             Content-Type: application/octet-stream\r\n\r\n"
        )
        .as_bytes(),
    );
    body.extend_from_slice(&file.bytes);
    body.extend_from_slice(format!("\r\n--{border}--\r\n").as_bytes());
    let kind = format!("multipart/form-data; boundary={border}");
    let mut all = vec![("content-type", kind.as_str())];
    all.extend_from_slice(headers);
    request(Method::POST, address, &all, body)
}

/// Joined as a form is sent: `a=1&b=2`, everything but letters, digits and `-._~` as `%20`.
pub(crate) fn form<'a>(fields: impl IntoIterator<Item = (&'a str, &'a str)>) -> String {
    let mut out = String::new();
    for (name, value) in fields {
        if !out.is_empty() {
            out.push('&');
        }
        escape(name, &mut out);
        out.push('=');
        escape(value, &mut out);
    }
    out
}

pub(crate) fn escape(text: &str, out: &mut String) {
    for byte in text.bytes() {
        if byte.is_ascii_alphanumeric() || matches!(byte, b'-' | b'.' | b'_' | b'~') {
            out.push(char::from(byte));
        } else {
            let digit = |n: u8| char::from_digit(u32::from(n), 16).unwrap_or('0');
            out.push('%');
            out.push(digit(byte >> 4).to_ascii_uppercase());
            out.push(digit(byte & 15).to_ascii_uppercase());
        }
    }
}

/// The fields of a form that was sent to us.
pub(crate) fn unform(body: &[u8]) -> Option<Vec<(String, String)>> {
    let plain = |text: &[u8]| -> Option<String> {
        let mut out = Vec::with_capacity(text.len());
        let mut bytes = text.iter();
        while let Some(byte) = bytes.next() {
            match byte {
                b'+' => out.push(b' '),
                b'%' => {
                    let mut digit = || char::from(*bytes.next()?).to_digit(16);
                    out.push(u8::try_from(digit()? * 16 + digit()?).ok()?);
                }
                _ => out.push(*byte),
            }
        }
        String::from_utf8(out).ok()
    };
    body.split(|b| *b == b'&')
        .filter(|f| !f.is_empty())
        .map(|field| {
            let cut = field.iter().position(|b| *b == b'=').unwrap_or(field.len());
            let (name, value) = field.split_at_checked(cut)?;
            Some((plain(name)?, plain(value.get(1..).unwrap_or(&[]))?))
        })
        .collect()
}

/// A field in an address; empty if there is none.
pub(crate) fn asked(address: &Uri, name: &str) -> String {
    let fields = address.query().and_then(|q| unform(q.as_bytes()));
    let found = fields.and_then(|f| f.into_iter().find(|f| f.0 == name));
    found.map(|f| f.1).unwrap_or_default()
}

/// What somebody brings back from a login page.
pub(crate) fn came_back(address: &Uri, code: &[&str], denied: &str) -> Result<Back, Error> {
    let state = asked(address, "state");
    if !is_state(&state) {
        return Err(Error::Damaged);
    }
    let code = code.iter().map(|name| asked(address, name));
    if let Some(code) = code.into_iter().find(|c| !c.is_empty()) {
        return Ok(Back::Code { code, state });
    }
    if denied.is_empty() || !asked(address, denied).is_empty() {
        return Ok(Back::Denied { state });
    }
    Err(Error::Damaged)
}

pub(crate) fn header<'a>(headers: &'a HeaderMap, name: &str) -> &'a str {
    headers
        .get(name)
        .and_then(|v| v.to_str().ok())
        .unwrap_or("")
}

/// A text in a JSON value, by names with `/` between; empty if there is none. Numbers count, too.
pub(crate) fn text(value: &Value, path: &str) -> String {
    match find(value, path) {
        Some(Value::String(text)) => text.clone(),
        Some(Value::Number(number)) => number.to_string(),
        _ => String::new(),
    }
}

/// A text that is there and not empty.
pub(crate) fn some(value: &Value, path: &str) -> Option<String> {
    Some(text(value, path)).filter(|t| !t.trim().is_empty())
}

pub(crate) fn whole(value: &Value, path: &str) -> Option<i64> {
    match find(value, path)? {
        Value::Number(number) => number.as_i64(),
        Value::String(text) => text.trim().parse().ok(),
        _ => None,
    }
}

pub(crate) fn flag(value: &Value, path: &str) -> bool {
    match find(value, path) {
        Some(Value::Bool(flag)) => *flag,
        Some(Value::String(text)) => text == "true",
        _ => false,
    }
}

pub(crate) fn list<'a>(value: &'a Value, path: &str) -> &'a [Value] {
    find(value, path)
        .and_then(Value::as_array)
        .map_or(&[], Vec::as_slice)
}

/// The texts or numbers in a list.
pub(crate) fn texts(value: &Value, path: &str) -> Vec<String> {
    list(value, path).iter().map(|v| text(v, "")).collect()
}

pub(crate) fn find<'a>(value: &'a Value, path: &str) -> Option<&'a Value> {
    path.split('/')
        .filter(|name| !name.is_empty())
        .try_fold(value, |value, name| value.get(name))
}

/// A token of the office, and how long it holds.
pub(crate) fn token(value: &Value, name: &str, seconds: &str) -> Heard<crate::kinds::Token> {
    let text = some(value, name).filter(|t| is_token(t));
    let seconds = whole(value, seconds).and_then(|s| u32::try_from(s).ok());
    match (text, seconds) {
        (Some(text), Some(seconds)) => Ok(crate::kinds::Token { text, seconds }),
        _ => Err(Fault::unclear()),
    }
}

/// A Chinese phone gets its `+86`; others stay as they are.
pub(crate) fn phone(given: Option<String>, country: &str) -> Option<String> {
    let bare: String = given?
        .chars()
        .filter(|c| c.is_ascii_digit() || *c == '+')
        .collect();
    if bare.is_empty() || bare.starts_with('+') {
        return Some(bare).filter(|b| b.len() > 1);
    }
    if !country.is_empty() {
        return Some(format!("+{country}{bare}"));
    }
    let chinese = bare.len() == 11 && bare.starts_with('1');
    Some(if chinese { format!("+86{bare}") } else { bare })
}

pub(crate) fn is_token(text: &str) -> bool {
    (1..=8192).contains(&text.len()) && text.bytes().all(|b| b.is_ascii_graphic())
}

pub(crate) fn check_token(text: &str) -> Result<(), Error> {
    is_token(text).then_some(()).ok_or(Error::BadField("token"))
}

/// Whether it can be what an office calls a person, a department or a message.
pub(crate) fn is_id(text: &str) -> bool {
    // `@all` is everybody.
    (1..=128).contains(&text.len())
        && !text.starts_with('@')
        && text
            .bytes()
            .all(|b| b.is_ascii_graphic() && !matches!(b, b',' | b'|' | b'/' | b'\\'))
}

/// A phone or a mail address as the offices take them: a Chinese phone without its `+86`.
pub(crate) fn contact(by: &Contact) -> Result<String, Error> {
    match by {
        Contact::Phone(phone) => {
            let odd = |c: &char| !matches!(c, ' ' | '-' | '(' | ')' | '.');
            let bare: String = phone.chars().filter(odd).collect();
            let digits = bare.strip_prefix('+').unwrap_or(&bare);
            if !(5..=20).contains(&digits.len()) || !digits.bytes().all(|b| b.is_ascii_digit()) {
                return Err(Error::BadField("phone"));
            }
            Ok(bare.strip_prefix("+86").unwrap_or(&bare).to_owned())
        }
        Contact::Email(email) => {
            let odd = |c: char| c.is_whitespace() || c.is_control();
            let parts = email.split_once('@');
            let whole = parts.is_some_and(|(name, host)| {
                !name.is_empty() && !host.is_empty() && !host.contains('@')
            });
            if whole && email.len() <= 254 && !email.contains(odd) {
                Ok(email.clone())
            } else {
                Err(Error::BadField("email"))
            }
        }
    }
}

fn is_state(text: &str) -> bool {
    (1..=128).contains(&text.len()) && text.bytes().all(|b| b.is_ascii_alphanumeric())
}

pub(crate) fn check_login(back: &str, state: &str) -> Result<(), Error> {
    if !is_address(back) {
        return Err(Error::BadField("back"));
    }
    is_state(state)
        .then_some(())
        .ok_or(Error::BadField("state"))
}

pub(crate) fn check_code(code: &str) -> Result<(), Error> {
    let fine = (1..=1024).contains(&code.len()) && code.bytes().all(|b| b.is_ascii_graphic());
    fine.then_some(()).ok_or(Error::BadField("code"))
}

pub(crate) fn check_call(call: &Call) -> Result<(), Error> {
    let fine = (16..=32).contains(&call.random.len())
        && call.random.bytes().all(|b| b.is_ascii_alphanumeric());
    fine.then_some(()).ok_or(Error::BadField("random"))
}

/// An address to go to, with nothing in it that would end it.
fn is_address(text: &str) -> bool {
    (text.starts_with("https://") || text.starts_with("http://"))
        && text.len() <= 2048
        && text.bytes().all(|b| b.is_ascii_graphic())
        && text
            .parse::<Uri>()
            .is_ok_and(|a| a.host().is_some_and(|h| !h.is_empty()))
}

/// Checks what every message has to have. `most`: the largest picture and file.
pub(crate) fn check(message: &Message, most: (usize, usize)) -> Result<(), Error> {
    let number = &message.number;
    let plain = |b: u8| b.is_ascii_alphanumeric() || matches!(b, b'-' | b'_');
    if !(1..=64).contains(&number.len()) || !number.bytes().all(plain) {
        return Err(Error::BadField("number"));
    }
    if !(1..=MOST).contains(&message.to.len()) || message.to.iter().any(|p| !is_id(p)) {
        return Err(Error::BadField("to"));
    }
    match &message.what {
        Content::Text(text) if text.trim().is_empty() => Err(Error::BadField("text")),
        Content::Text(_) => Ok(()),
        Content::Card(card) => check_card(card),
        Content::Picture(file) => check_file(file, most.0),
        Content::File(file) => check_file(file, most.1),
    }
}

pub(crate) fn check_card(card: &Card) -> Result<(), Error> {
    if card.title.trim().is_empty() {
        return Err(Error::BadField("title"));
    }
    if !is_address(&card.link) {
        return Err(Error::BadField("link"));
    }
    if card
        .state
        .as_ref()
        .is_some_and(|s| s.text.trim().is_empty())
    {
        return Err(Error::BadField("state"));
    }
    Ok(())
}

fn check_file(file: &File, most: usize) -> Result<(), Error> {
    let odd = |c: char| c.is_control() || matches!(c, '"' | '/' | '\\');
    let named = (1..=200).contains(&file.name.len()) && !file.name.contains(odd);
    // No office takes less than six bytes from all the others.
    if named && (6..=most).contains(&file.bytes.len()) {
        Ok(())
    } else {
        Err(Error::BadField("file"))
    }
}

/// Cut to so many letters, with `…` where something is missing.
pub(crate) fn short(text: &str, most: usize) -> String {
    match text.char_indices().nth(most) {
        None => text.to_owned(),
        Some(_) => {
            let mut out: String = text.chars().take(most.saturating_sub(1)).collect();
            out.push('…');
            out
        }
    }
}

/// People, each once.
pub(crate) fn once(people: &[String]) -> Vec<String> {
    let mut seen = std::collections::HashSet::with_capacity(people.len());
    let new = people.iter().filter(|p| seen.insert(p.as_str()));
    new.cloned().collect()
}

pub(crate) fn millis(text: &str) -> Option<Timestamp> {
    Timestamp::from_millisecond(text.parse().ok()?).ok()
}

/// As JSON with its fields by name, always the same: a program that turns on `preserve_order` of `serde_json` has them in any order.
#[cfg(feature = "feishu")]
pub(crate) fn sorted(mut value: Value) -> String {
    value.sort_all_objects();
    value.to_string()
}

pub(crate) fn hash(bytes: &[u8]) -> String {
    hex(digest(&SHA256, bytes).as_ref())
}

pub(crate) fn hex(bytes: &[u8]) -> String {
    let digit = |n: u8| char::from_digit(u32::from(n), 16).unwrap_or('0');
    let digits = bytes.iter().flat_map(|b| [digit(b >> 4), digit(b & 15)]);
    digits.collect()
}

pub(crate) fn to_64(bytes: &[u8]) -> String {
    STANDARD.encode(bytes)
}

pub(crate) fn from_64(text: &str) -> Option<Vec<u8>> {
    STANDARD.decode(text).ok()
}

/// Whether two texts are the same, without saying by the time it takes how far they are.
pub(crate) fn same(one: &str, other: &str) -> bool {
    aws_lc_rs::constant_time::verify_slices_are_equal(one.as_bytes(), other.as_bytes()).is_ok()
}

/// What to answer an office with.
pub(crate) fn reply(kind: &'static str, body: Vec<u8>) -> Response<Vec<u8>> {
    let mut out = Response::new(body);
    out.headers_mut()
        .insert(http::header::CONTENT_TYPE, HeaderValue::from_static(kind));
    out
}

/// Undone what AES in blocks leaves: the key and the start are given, the end is not looked at.
pub(crate) fn decrypt(key: &[u8; 32], start: &[u8], mut secret: Vec<u8>) -> Option<Vec<u8>> {
    use aws_lc_rs::cipher::{AES_256, DecryptingKey, DecryptionContext, UnboundCipherKey};
    let start: [u8; 16] = start.try_into().ok()?;
    let key = DecryptingKey::cbc(UnboundCipherKey::new(&AES_256, key).ok()?).ok()?;
    let context = DecryptionContext::Iv128(start.into());
    key.decrypt(&mut secret, context).ok()?;
    Some(secret)
}

/// Without what fills the last block: its last byte says how much that is, up to `most`.
pub(crate) fn unfill(mut plain: Vec<u8>, most: usize) -> Option<Vec<u8>> {
    let fill = *plain.last()?;
    let count = usize::from(fill);
    let keep = plain.len().checked_sub(count)?;
    let filled = plain.get(keep..)?.iter().all(|b| *b == fill);
    if !(1..=most).contains(&count) || !filled {
        return None;
    }
    plain.truncate(keep);
    Some(plain)
}

/// Puts something into an object, `text/content` into one within it.
pub(crate) fn put(value: &mut Value, path: &str, what: impl Into<Value>) {
    let (inside, name) = path.rsplit_once('/').unwrap_or(("", path));
    let mut at = Some(value);
    for part in inside.split('/').filter(|p| !p.is_empty()) {
        at = at.and_then(|v| v.get_mut(part));
    }
    if let Some(object) = at.and_then(Value::as_object_mut) {
        object.insert(name.to_owned(), what.into());
    }
}
