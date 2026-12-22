use http::{Request, Response};
use serde_json::Value;
use workchat::{Answer, Call, Card, Colour, Content, File, Message, State, Talk};

/// A request that was sent: method, address, body.
#[derive(Debug)]
pub(crate) struct Heard {
    pub how: String,
    pub uri: String,
    pub body: String,
    pub bearer: String,
}

impl Heard {
    pub(crate) fn json(&self) -> Value {
        serde_json::from_str(&self.body).unwrap()
    }
}

/// Goes through a talk with these answers: all that was sent, and what came of it.
pub(crate) fn play<T>(mut talk: Talk<T>, answers: &[&str]) -> (Vec<Heard>, Answer<T>) {
    let mut sent = Vec::new();
    for (n, body) in answers.iter().enumerate() {
        let request = talk.request();
        let bearer = ["authorization", "x-acs-dingtalk-access-token"]
            .iter()
            .find_map(|h| request.headers().get(*h));
        sent.push(Heard {
            how: request.method().to_string(),
            uri: request.uri().to_string(),
            body: String::from_utf8_lossy(request.body()).into_owned(),
            bearer: bearer.map_or("", |b| b.to_str().unwrap()).to_owned(),
        });
        let what = talk.hear(&answer(200, body));
        if n + 1 == answers.len() {
            return (sent, what);
        }
        assert_eq!(what.is_more(), Some(()), "answer {n}: {body}");
    }
    panic!("no answers")
}

pub(crate) fn done<T: std::fmt::Debug>(talk: Talk<T>, answers: &[&str]) -> (Vec<Heard>, T) {
    match play(talk, answers) {
        (sent, Answer::Done(done)) => (sent, done),
        (sent, other) => panic!("{other:?} after {sent:?}"),
    }
}

trait More {
    fn is_more(&self) -> Option<()>;
}

impl<T> More for Answer<T> {
    fn is_more(&self) -> Option<()> {
        matches!(self, Self::More).then_some(())
    }
}

pub(crate) fn answer(status: u16, body: &str) -> Response<Vec<u8>> {
    let out = Response::builder().status(status);
    out.body(body.as_bytes().to_vec()).unwrap()
}

pub(crate) fn call() -> Call {
    Call {
        now: "2026-12-22T17:30:00Z".parse().unwrap(),
        random: "f81d4fae7dec11d0a765".to_owned(),
    }
}

pub(crate) fn pushed(address: &str, body: &str) -> Request<Vec<u8>> {
    let out = Request::builder().method("POST").uri(address);
    out.body(body.as_bytes().to_vec()).unwrap()
}

pub(crate) fn card() -> Card {
    Card {
        title: "Order 17 waits for you".to_owned(),
        text: "Two chairs <b>&</b>".to_owned(),
        rows: vec![("Amount".to_owned(), "€ 40.00".to_owned())],
        link: "https://example.com/orders/17?a=1&b=2".to_owned(),
        button: String::new(),
        state: Some(State {
            text: "Waiting".to_owned(),
            colour: Colour::Orange,
        }),
    }
}

pub(crate) fn message(to: &[&str], what: Content) -> Message {
    Message {
        number: "M-17".to_owned(),
        to: to.iter().map(|p| (*p).to_owned()).collect(),
        what,
    }
}

pub(crate) fn file(name: &str) -> File {
    File {
        name: name.to_owned(),
        bytes: b"%PDF-1.7 and more".to_vec(),
    }
}
