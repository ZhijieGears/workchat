use std::fmt;

use http::{Request, Response, Uri};
use jiff::Timestamp;

use crate::error::Error;

/// A chat a company works with: what `WeCom`, `DingTalk` and `Feishu` do alike.
///
/// `token` is the text of the [`Token`] the office gave us, everywhere but in [`Office::token`].
pub trait Office: Send + Sync {
    /// Asks for the token everything else needs. Keep it until it ends, and share it.
    fn token(&self) -> Result<Talk<Token>, Error>;

    /// The page to send somebody to who wants to log in. They come back to `back` with a code, and
    /// with `state`: 1 to 128 letters and digits by which you know that you sent them.
    fn login_page(&self, back: &str, state: &str, place: Place) -> Result<String, Error>;

    /// What somebody brings who comes back from the login page, by the address they came to.
    fn came_back(&self, address: &Uri) -> Result<Back, Error>;

    /// Asks who it is that logs in.
    fn who(&self, token: &str, login: &Login) -> Result<Talk<Person>, Error>;

    /// Asks for all departments and people the app may see. More than `most` of both are refused
    /// with [`Why::Many`].
    fn company(&self, token: &str, most: usize) -> Result<Talk<Company>, Error>;

    /// Asks for one person. `None`: there is none.
    fn person(&self, token: &str, id: &str) -> Result<Talk<Option<Person>>, Error>;

    /// Asks which person has this phone or mail address. `None`: nobody.
    fn find(&self, token: &str, by: &Contact) -> Result<Talk<Option<String>>, Error>;

    /// Sends a message.
    fn send(&self, token: &str, message: &Message) -> Result<Talk<Sent>, Error>;

    /// Changes a card that was sent. `ids` are those of [`Sent`]; those it could not be done for
    /// come back.
    fn change(&self, token: &str, ids: &[String], card: &Card) -> Result<Talk<Vec<Missed>>, Error>;

    /// Asks who has read a message.
    fn seen(&self, token: &str, ids: &[String]) -> Result<Talk<Reading>, Error>;

    /// Takes a message back. Those of `ids` it could not be done for come back.
    fn take_back(&self, token: &str, ids: &[String]) -> Result<Talk<Vec<Missed>>, Error>;

    /// Reads what the office sends to our address, once it is known to come from there, and says
    /// what to answer.
    fn events(&self, sent: &Request<Vec<u8>>, call: &Call) -> Result<Pushed, Error>;
}

/// One thing asked of an office, in as many requests as it takes: send [`Talk::request`], and give
/// [`Talk::hear`] what came back, until it says something other than [`Answer::More`].
pub struct Talk<T> {
    request: Request<Vec<u8>>,
    step: Box<dyn Step<T>>,
    over: bool,
}

/// What goes on in a talk.
pub(crate) trait Step<T>: Send {
    fn hear(&mut self, answer: &Response<Vec<u8>>) -> Turn<T>;

    /// What there is already, if it is worth something without the rest.
    fn give_up(&mut self) -> Option<T> {
        None
    }
}

impl<T, F: FnMut(&Response<Vec<u8>>) -> Turn<T> + Send> Step<T> for F {
    fn hear(&mut self, answer: &Response<Vec<u8>>) -> Turn<T> {
        self(answer)
    }
}

/// What an answer leads to.
pub(crate) enum Turn<T> {
    More(Request<Vec<u8>>),
    Done(T),
    Refused(Why, Said),
    Unknown(Said),
}

impl<T> Talk<T> {
    pub(crate) fn new(
        request: Request<Vec<u8>>,
        step: impl FnMut(&Response<Vec<u8>>) -> Turn<T> + Send + 'static,
    ) -> Self {
        Self::with(request, step)
    }

    pub(crate) fn with(request: Request<Vec<u8>>, step: impl Step<T> + 'static) -> Self {
        Self {
            request,
            step: Box::new(step),
            over: false,
        }
    }

    /// Ends it before its time: when no answer comes, or it says [`Why::Often`] or
    /// [`Answer::Unknown`] again and again. For `send` this gives what was sent until now, with
    /// everybody else in `missed`: [`Why::Unsure`] for those the last request was for, and
    /// [`Why::Untried`] for the rest. For everything else, and once it is over, `None`.
    pub fn give_up(mut self) -> Option<T> {
        if self.over { None } else { self.step.give_up() }
    }

    /// The request to send now.
    pub fn request(&self) -> &Request<Vec<u8>> {
        &self.request
    }

    /// Takes the answer to [`Talk::request`].
    pub fn hear(&mut self, answer: &Response<Vec<u8>>) -> Answer<T> {
        if self.over {
            return Answer::Unknown(Said {
                code: "over".to_owned(),
                text: "nothing more was asked".to_owned(),
            });
        }
        match self.step.hear(answer) {
            Turn::More(request) => {
                self.request = request;
                Answer::More
            }
            Turn::Done(done) => {
                self.over = true;
                Answer::Done(done)
            }
            Turn::Refused(why, said) => {
                // What came too often may be sent again.
                self.over = !matches!(why, Why::Often);
                Answer::Refused(why, said)
            }
            Turn::Unknown(said) => Answer::Unknown(said),
        }
    }
}

impl<T> fmt::Debug for Talk<T> {
    /// Without the request, as there is a token or a secret in it.
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("Talk").finish_non_exhaustive()
    }
}

/// What came of an answer.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Answer<T> {
    /// There is another request to send.
    More,
    /// That was the last one, and this came of it.
    Done(T),
    /// It will not be done, and asking the same again does not help, but for [`Why::Often`].
    Refused(Why, Said),
    /// Nobody knows whether it was done. The same request can be sent once more.
    Unknown(Said),
}

/// Why something was refused.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Why {
    /// There is no such person, department or message, or the app may not see or write to them.
    NotFound,
    /// Whoever logs in does not belong to the company, or may not use the app.
    Outside,
    /// The code of the login is wrong, used or too old: log in again.
    Code,
    /// The token has ended: ask for a new one.
    Token,
    /// The app may not do this, its secret is wrong, or our address is not on the office's list.
    Rights,
    /// Too much at once or today: wait, then hear on.
    Often,
    /// More people and departments than was allowed.
    Many,
    /// Something else in the request: read [`Said`].
    Wrong,
    /// Only in what [`Talk::give_up`] gives: they may have it or not.
    Unsure,
    /// Only in what [`Talk::give_up`] gives: it was never tried.
    Untried,
}

/// What the office said, for the log.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Said {
    /// The office's own code.
    pub code: String,
    /// Its words.
    pub text: String,
}

/// What everything else is asked with.
#[derive(Clone, PartialEq, Eq)]
pub struct Token {
    /// The token itself, up to some 4,000 letters: whoever has it can do what the app can.
    pub text: String,
    /// How many seconds it holds.
    pub seconds: u32,
}

impl fmt::Debug for Token {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("Token")
            .field("seconds", &self.seconds)
            .finish_non_exhaustive()
    }
}

/// Where somebody logs in.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Default)]
pub enum Place {
    /// In a browser, by a page of the office with a code to scan.
    #[default]
    Browser,
    /// In the app of the office itself, where they are known already.
    Inside,
}

/// What somebody brings who comes back from the login page.
#[derive(Clone, PartialEq, Eq)]
pub enum Back {
    /// They agreed.
    Code {
        /// What to ask with who it is.
        code: String,
        /// The `state` they were sent with. If it is not the one you gave this browser, stop.
        state: String,
    },
    /// They did not agree.
    Denied {
        /// The `state` they were sent with.
        state: String,
    },
}

impl fmt::Debug for Back {
    /// Without the code: whoever has it can log in.
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let (name, state) = match self {
            Self::Code { state, .. } => ("Code", state),
            Self::Denied { state } => ("Denied", state),
        };
        f.debug_struct(name)
            .field("state", state)
            .finish_non_exhaustive()
    }
}

/// A login to be asked about.
#[derive(Clone, Default, PartialEq, Eq)]
pub struct Login {
    /// The code they brought.
    pub code: String,
    /// The address the login page was made with, if there was one.
    pub back: String,
    /// Where they logged in.
    pub place: Place,
}

impl fmt::Debug for Login {
    /// Without the code: whoever has it can log in.
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("Login")
            .field("back", &self.back)
            .field("place", &self.place)
            .finish_non_exhaustive()
    }
}

/// Somebody who works in the company.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Person {
    /// What the office calls them: the same as long as they are in the company.
    pub id: String,
    /// What all apps of the same developer call them, at DingTalk and Feishu.
    pub union: Option<String>,
    /// The name.
    pub name: Option<String>,
    /// The phone, with `+86` in front if it is a Chinese one.
    pub phone: Option<String>,
    /// The mail address in the company, or else their own.
    pub email: Option<String>,
    /// The number the company gave them.
    pub number: Option<String>,
    /// What they do.
    pub title: Option<String>,
    /// Address of the picture.
    pub picture: Option<String>,
    /// The departments, by id. Empty: directly under the company, or in none the app may see.
    pub departments: Vec<String>,
    /// The person above them, by id.
    pub boss: Option<String>,
    /// Whether they use the account.
    pub standing: Standing,
}

/// Whether somebody uses their account.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Standing {
    /// They do.
    #[default]
    Active,
    /// Not yet.
    Waiting,
    /// The company stopped it.
    Stopped,
    /// They have left.
    Gone,
}

/// A department.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Department {
    /// What the office calls it.
    pub id: String,
    /// The name.
    pub name: String,
    /// The department it belongs to, by id. `None`: directly under the company, or under one the
    /// app may not see.
    pub parent: Option<String>,
    /// Who leads it, by id.
    pub leads: Vec<String>,
}

/// All that the app may see, each once. The departments make a tree: every one that is named, as
/// `parent` or in `departments`, is there, and none is above itself.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Company {
    /// The departments, by id.
    pub departments: Vec<Department>,
    /// The people, by id.
    pub people: Vec<Person>,
}

/// What to find somebody by.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Contact {
    /// The phone, with `+` and the number of the country.
    Phone(String),
    /// The mail address.
    Email(String),
}

/// A message.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Message {
    /// Our number for it: 1 to 64 letters, digits, `-` and `_`.
    pub number: String,
    /// Who gets it, by the ids of [`Person`]: 1 to 10,000, each for themselves.
    pub to: Vec<String>,
    /// What it says.
    pub what: Content,
}

/// What a message says.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Content {
    /// Plain words.
    Text(String),
    /// A card with an address behind it.
    Card(Card),
    /// A picture, as JPEG or PNG.
    Picture(File),
    /// A file.
    File(File),
}

/// A card: a title, some words, and where to go from it.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Card {
    /// The title.
    pub title: String,
    /// Some words; may be empty.
    pub text: String,
    /// What it is called, and what it is: `("Amount", "€ 40.00")`.
    pub rows: Vec<(String, String)>,
    /// Where a tap leads.
    pub link: String,
    /// What the button says, where there is one. Empty: nothing of ours.
    pub button: String,
    /// How it stands, if that may change: `Waiting`, and later `Agreed`.
    pub state: Option<State>,
}

/// How a card stands.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct State {
    /// In a word or two.
    pub text: String,
    /// In what colour.
    pub colour: Colour,
}

/// The colour of a state.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Colour {
    /// Nothing special.
    #[default]
    Grey,
    /// Somebody has to do something.
    Orange,
    /// Good.
    Green,
    /// Not good.
    Red,
}

/// A file to send.
#[derive(Clone, PartialEq, Eq)]
pub struct File {
    /// Its name, with the ending.
    pub name: String,
    /// What is in it.
    pub bytes: Vec<u8>,
}

impl fmt::Debug for File {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("File")
            .field("name", &self.name)
            .field("bytes", &self.bytes.len())
            .finish()
    }
}

/// A message that was sent.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Sent {
    /// What the office calls it: one or more, as large numbers of people are split. Keep them all.
    pub ids: Vec<String>,
    /// Who does not get it, and why.
    pub missed: Vec<Missed>,
}

/// Somebody a message did not reach, or a message something could not be done with.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Missed {
    /// The id you gave: of the person, or of the message.
    pub id: String,
    /// Why.
    pub why: Why,
    /// What the office said to it; often nothing.
    pub said: Said,
}

/// Who read the messages that were asked about.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Reading {
    /// How it stands with each person.
    pub people: Vec<Seen>,
    /// The messages it could not be told for.
    pub missed: Vec<Missed>,
}

/// Whether somebody read a message.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Seen {
    /// Who.
    pub person: String,
    /// Whether they did.
    pub how: How,
}

/// How a message fared with one person.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum How {
    /// They read it.
    Read,
    /// It is there, unread.
    Unread,
    /// They did not get it.
    Missed(Why),
}

/// What an answer to a push is made with.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Call {
    /// The time now.
    pub now: Timestamp,
    /// 16 to 32 letters and digits nobody can guess, new each time.
    pub random: String,
}

/// Something the office sent to our address.
#[derive(Clone, Debug)]
pub struct Pushed {
    /// What happened: usually one thing, or none if the office only tried our address.
    pub events: Vec<Event>,
    /// What to answer, once the events are kept: at once, as it waits a second or a few.
    pub reply: Response<Vec<u8>>,
}

/// Something that happened.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Event {
    /// The same if it is sent again: do nothing the second time.
    pub id: String,
    /// When.
    pub at: Option<Timestamp>,
    /// What.
    pub what: What,
}

/// What happened.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum What {
    /// Somebody came or is described otherwise: ask for them again.
    Person(String),
    /// Somebody left the company, or the app may no longer see them.
    PersonGone(String),
    /// Somebody has another id now, only at WeCom.
    PersonRenamed {
        /// The id they had.
        old: String,
        /// The id they have.
        new: String,
    },
    /// Departments, or what the app may see: ask for the company again.
    Departments,
    /// Somebody read messages, by the ids of [`Sent`].
    Read {
        /// Who.
        person: String,
        /// Which.
        ids: Vec<String>,
    },
    /// Somebody wrote to the app.
    Wrote {
        /// Who.
        person: String,
        /// The words of a text, or of a text with pictures and links in it. Empty for all else.
        text: String,
        /// What kind of message it was, as the office calls it: `text`, `image`, `file`, `post`.
        kind: String,
        /// Whether it was in a group with others.
        group: bool,
    },
    /// Something else, as the office calls it.
    Other(String),
}
