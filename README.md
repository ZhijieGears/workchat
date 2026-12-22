# workchat

The chat a company works with: who logs in, who works in the company, messages to them, and what they press and write. For WeCom (企业微信), DingTalk (钉钉) and Feishu (飞书), all three in the same way. A Rust library.

| | WeCom | DingTalk | Feishu |
|---|---|---|---|
| Feature, type | `wecom`, `WeCom` | `dingtalk`, `DingTalk` | `feishu`, `Feishu` |
| Log in with a browser | yes | yes | yes |
| Log in inside of the chat | yes | yes, the page needs a script for the code (1) | yes |
| All departments and people | yes, without phone, mail address and picture (2) | yes | yes |
| Find somebody by phone, by mail address | both | phone | both |
| Text, card, picture, file | yes | yes | yes |
| Change a card that was sent | no | its state only, within 7 days | all of it, within 14 days |
| Ask who has read it | no | yes, within 24 hours, also who has not | yes, within 7 days |
| Take a message back | within 24 hours | yes | as long as the company allows |
| Tells when people change | yes | yes | yes |
| Tells what somebody wrote to the app | yes | no | yes |
| Tells who read a message | no | no | yes |

1. `login_page` is `NotOffered` there: let the page call `requestAuthCode` of DingTalk's JSAPI and give its code to `who` with `place: Place::Inside`.
2. An app made by the company itself has not been told these since 2022. The person agrees to it at their first login if `private` is set, or `find` them by the phone you know.

For apps a company makes for itself; not for apps sold to many companies.

It sends nothing itself. It makes the request, your program sends it, and it says what the answer means and whether there is more to ask. It has no network, no clock, no chance, no threads, and logs nothing.

It does not: write to groups, departments or everybody at once, decide things by buttons inside the chat (the card leads to your system, where logins and rights hold), change the company's people, or do attendance, calendars and approvals.

## Use

```toml
[dependencies]
workchat = { git = "https://github.com/ZhijieGears/workchat", tag = "v0.1.0", features = ["feishu"] }
http = "1.6"
jiff = "1.1"
```

No feature is on by itself. `http` and `jiff` are in the types you exchange with it. There is no `unsafe` code in it.

### Ask, send, hear

Every function gives a `Talk`: one matter, in as many requests as it takes. One loop of yours serves all of them:

```rust
use http::{Request, Response};
use workchat::{Answer, Talk, Why};

/// `send` is your client. It gives `None` if no answer came.
fn run<T>(
    mut talk: Talk<T>,
    send: impl Fn(&Request<Vec<u8>>) -> Option<Response<Vec<u8>>>,
) -> Result<T, String> {
    let mut tries = 0;
    loop {
        // No answer at all: the same request once more, as with `Unknown`.
        let answer = send(talk.request()).map(|a| talk.hear(&a));
        match answer {
            Some(Answer::Done(done)) => return Ok(done),
            Some(Answer::More) => { tries = 0; continue }
            Some(Answer::Refused(why, said)) if why != Why::Often => {
                return Err(format!("{why:?} {} {}", said.code, said.text));
            }
            Some(Answer::Refused(..) | Answer::Unknown(_)) | None => tries += 1,
        }
        if tries == 4 {
            // Of a message some may have it already: this says who.
            return talk.give_up().ok_or("later".into());
        }
        // Wait here: a second, then longer.
    }
}

use workchat::{Feishu, FeishuKeys, Office};

# fn main() -> Result<(), Box<dyn std::error::Error>> {
// Once, and kept: all threads may share it.
let feishu = Feishu::new(&FeishuKeys {
    app: "cli_a1b2".into(),
    secret: "secret-of-the-app".into(),
    ..FeishuKeys::default()
})?;

// This one stands for the office.
let office = |request: &Request<Vec<u8>>| {
    assert_eq!(request.uri(), "https://accounts.feishu.cn/oauth/v3/token");
    let body = br#"{"code":0,"access_token":"t-1","expires_in":7200}"#;
    Some(Response::new(body.to_vec()))
};
let token = run(feishu.token()?, office)?;
assert_eq!((token.text.as_str(), token.seconds), ("t-1", 7200));
# Ok(())
# }
```

If nothing comes any more, `give_up` ends a `send` with what was sent until then; see below. For all other matters it gives `None`: begin again later.

**Keep the token and share it.** Everything else takes `&token.text`. Ask for a new one some minutes before `seconds` are over, one at a time, and once after `Refused(Why::Token, _)`; the offices count how often you ask. After `Token` begin again with a new `Talk`.

Tokens and secrets stand in the addresses and bodies of the requests: do not log these. Do not let your client follow redirects.

`WeCom`, `DingTalk` and `Feishu` are all `Office`, a trait that can be a `Box<dyn Office>` or `Arc<dyn Office>`.

### Log in

```rust
use workchat::{Back, Login, Office, Place, WeCom, WeComKeys};

# fn main() -> Result<(), Box<dyn std::error::Error>> {
let wecom = WeCom::new(&WeComKeys {
    corp: "ww1234567890abcdef".into(),
    agent: 1000002,
    secret: "secret-of-the-app".into(),
    same_within: 1800,
    ..WeComKeys::default()
})?;

// Send the browser there. Keep `state` with this browser, in a cookie.
let back = "https://example.com/login/wecom";
let state = "f81d4fae7dec11d0a765"; // random, new each time
let page = wecom.login_page(back, state, Place::Browser)?;
assert!(page.starts_with("https://login.work.weixin.qq.com/"));

// They come back to `back`.
let came = "https://example.com/login/wecom?code=C1&state=f81d4fae7dec11d0a765".parse()?;
match wecom.came_back(&came)? {
    Back::Code { code, state: theirs } => {
        assert_eq!(theirs, state); // if not: stop, somebody else sent them
        let login = Login { code, back: back.into(), place: Place::Browser };
        let mut talk = wecom.who("the-token", &login)?;
        let answer = http::Response::new(br#"{"errcode":0,"userid":"ada"}"#.to_vec());
        let workchat::Answer::Done(person) = talk.hear(&answer) else { panic!() };
        assert_eq!(person.id, "ada"); // is there an account for "ada" with us?
    }
    Back::Denied { .. } => println!("they did not agree"),
}
# Ok(())
# }
```

- `who` says who it is, nothing more: whether they may come in is for your system. `Refused(Why::Outside, _)` is somebody who does not belong to the company; at DingTalk set `corp`, so that it can tell. `Refused(Why::Code, _)`: send them to the login page again. A code is good once, for some minutes.
- `Person::id` is what to keep with your account, together with which office. Never join accounts by phone or mail address: these change hands, and people enter some of them themselves.
- `Place::Inside` is for a page opened in the app of the office: they are known there and see nothing. The letters `WxWork`, `DingTalk` and `Lark` or `Feishu` in the `User-Agent` tell.

### The people of the company

`company(token, most)` gives all departments and people the app may see, each once. It takes one request for each department, two at DingTalk, and more for large ones, so do it at night, and in between one person at a time when an event says so.

```rust
use workchat::{DingTalk, DingTalkKeys, Office, Standing};

# fn main() -> Result<(), Box<dyn std::error::Error>> {
let dingtalk = DingTalk::new(&DingTalkKeys {
    app: "dingabc".into(),
    secret: "secret-of-the-app".into(),
    agent: 41,
    corp: "ding9f50".into(),
    ..DingTalkKeys::default()
})?;
let mut talk = dingtalk.company("the-token", 20_000)?;
// The office answers one after another; `run` from above does this.
for answer in [
    r#"{"errcode":0,"result":[{"dept_id":10,"name":"Sales","parent_id":1}]}"#,
    r#"{"errcode":0,"result":[]}"#,
    r#"{"errcode":0,"result":{"has_more":false,"list":[]}}"#,
] {
    let more = talk.hear(&http::Response::new(answer.into()));
    assert_eq!(more, workchat::Answer::More);
}
let last = r#"{"errcode":0,"result":{"has_more":false,"list":[
    {"userid":"ada","name":"Ada","dept_id_list":[10],"leader":true,"active":true}]}}"#;
let workchat::Answer::Done(company) = talk.hear(&http::Response::new(last.into())) else { panic!() };
assert_eq!(company.departments[0].leads, ["ada"]);
assert_eq!(company.people[0].standing, Standing::Active);
# Ok(())
# }
```

- The company itself is no department: `parent: None` and an empty `departments` mean directly under it.
- The departments are a tree: `parent` and `departments` only name what is in the list. One under a department the app may not see has `parent: None`.
- If the office leaves a list out, or gives it no end, you get `Unknown` and never a part of the company.
- Who is not in there any more has left, or the app may no longer see them. If suddenly many are missing, somebody changed what the app may see: ask a person before you close accounts.
- More than `most` departments and people together: `Refused(Why::Many, _)`.

### Send

```rust
use workchat::{Card, Colour, Content, Message, State};

let message = Message {
    number: "M-2026-17".into(), // yours
    to: vec!["ou_1".into(), "ou_2".into()], // Person::id
    what: Content::Card(Card {
        title: "Order 17 waits for you".into(),
        rows: vec![("Amount".into(), "€ 40.00".into())],
        link: "https://example.com/orders/17".into(),
        state: Some(State { text: "Waiting".into(), colour: Colour::Orange }),
        ..Card::default()
    }),
};
# let _ = message;
```

`send(token, &message)` gives `Sent { ids, missed }`. Keep all `ids`: `change`, `seen` and `take_back` take them. `missed` has who does not get it, why, and what the office said to it. What concerns some people only, as somebody who left, does not stop it. If it breaks off when some have it already, you get `Done` with the others in `missed`, not `Refused`. DingTalk does not say at once whom it does not know; ask `seen` some minutes later.

If answers stay away or say `Often` again and again, `talk.give_up()` gives the same `Sent`: with `Why::Unsure` in `missed` are those the last request was for, who may have it, and with `Why::Untried` those it never came to. Send a new message to these.

**Sent twice?** After `Unknown` or no answer the message may be there. Sending the same request again is safe

- at Feishu for an hour: it knows number, person and content again, also in a new `Talk`. What differs in one of them is another message: so give two that say the same, and are both to come, two numbers;
- at WeCom for as long as `same_within` says; 0 is not at all. It goes by the words and the people, not by `number`: the same reminder twice within that time comes once;
- at DingTalk always: it gives nobody the same words twice on one day. So put into a reminder what makes it different, as the time.

What fits, and what becomes of the rest:

| | WeCom | DingTalk | Feishu |
|---|---|---|---|
| Text | 2,048 bytes | about 2,000 bytes | 100,000 bytes |
| Card: title, text, rows | 128 letters; the rest 512 together | 50 letters; 6 rows; all together 2,048 bytes | 200 letters; text 2,000; each row 200; all together 30,000 bytes |
| Picture, file (6 bytes or more) | 10 MB, 20 MB | 20 MB, 20 MB | 10 MB, 30 MB |
| The button says | `button`, 4 letters | has none | `button`, or 查看 |
| `state` is | the first line, coloured | a bar | a mark beside the title |
| People in one request | 1,000 | 100; 5 with a `state` | 1 |

A text, file or picture that is too large is `bad_field`. What is too long in the title and text of a card is cut, with `…`; if the rows alone are too large, `bad_field: card`. WeCom shows as many rows as there is room for, DingTalk the first six.

Of a `state` 64 letters are shown. Nobody can be called by a text (`<at>` at Feishu), and nothing in a card is read as HTML or Markdown. WeCom makes links of `<a href>` in a text, and Feishu of `[words](address)`: take what others wrote out of texts, or put it into a card.

`change(token, &ids, &card)` puts the card in the place of the first one, at DingTalk only `card.state`, which must be there. `change` and `take_back` give a `Vec<Missed>`, the messages it could not be done for, and go on with the others: empty is all done. `seen` gives `Reading { people, missed }`.

### What the office tells you

Give the office an address. It sends there, by POST, what happens, and once a question whether the address is yours (WeCom by GET). `events` answers both:

```rust
use workchat::{Call, Error, Feishu, FeishuKeys, Office, What};

# fn main() -> Result<(), Box<dyn std::error::Error>> {
let feishu = Feishu::new(&FeishuKeys {
    app: "cli_a1b2".into(),
    secret: "secret-of-the-app".into(),
    push_token: "Verification-Token".into(),
    push_key: "Encrypt-Key".into(),
    ..FeishuKeys::default()
})?;

// Method, address, headers and body exactly as they came.
let request = http::Request::post("https://example.com/push/feishu").body(b"{}".to_vec())?;
let call = Call {
    now: "2026-12-22T17:30:00Z".parse()?, // the real time
    random: "f81d4fae7dec11d0a765".into(), // new each time
};
match feishu.events(&request, &call) {
    Ok(pushed) => {
        for event in &pushed.events {
            // Seen `event.id` before? Then leave it.
            match &event.what {
                What::Person(id) => println!("ask for {id} again"),
                What::PersonGone(id) => println!("{id} has left"),
                What::PersonRenamed { old, new } => println!("{old} is {new} now"),
                What::Departments => println!("ask for the company again"),
                What::Read { person, ids } => println!("{person} read {ids:?}"),
                // `text` is empty for a picture or a file.
                What::Wrote { person, text, kind, group } => println!("{person}: {kind} {text} {group}"),
                What::Other(name) => println!("{name}: nothing to do"),
            }
        }
        // First store the events, then answer with `pushed.reply`.
    }
    Err(Error::BadSignature | Error::NotOurs) => println!("answer 403"),
    // `Damaged`; or our own fault: no `push_key` set, or a bad `random`.
    Err(error) => println!("log {error}, answer 400"),
}
# Ok(())
# }
```

- Store and answer at once, and do the work later: WeCom waits 1 second, DingTalk 1.5, Feishu 3; then they send it again. They may send the same twice, and in another order.
- An event may also get lost, so ask for the whole company once a day.
- A wrong `Verification Token` at Feishu is `BadSignature`; `NotOurs` is signed rightly, for another app or company.
- Feishu tells what is written in groups the app is in, too: `group` is `true`. You can only write to the person.
- An old push somebody recorded is signed, too: keep the ids of a few days. Asking for a person again does no harm.

## Set up at the office

| | The app needs |
|---|---|
| WeCom | your address in 企业可信IP; the host of `back` in 企业微信授权登录 and 网页授权; for `find` and `company` the people in 可见范围. Its events about people come from the 通讯录同步 tool, with a token and key of their own: make a second `WeCom` with these |
| DingTalk | `qyapi_get_department_list`, `qyapi_get_department_member`, `qyapi_get_member`, `qyapi_get_member_by_mobile`, `Contact.User.Read`; `back` in 登录与分享 |
| Feishu | `contact:contact:readonly_as_app` or, for each field, `contact:user.base:readonly`, `contact:user.phone:readonly` and the like; `contact:user.id:readonly` for `find`; `im:message:send_as_bot`, `im:resource`; `back` in 重定向 URL; the bot switched on |

What the app may not see is missing from the answers, or they are `Refused(Why::Rights, _)`.

## All there is

Everything is `Clone`, `Debug` and comparable by `==` unless said. Nothing shows a secret, a token or the code of a login when printed with `{:?}`.

| | |
|---|---|
| `WeCom::new(&WeComKeys)`, `DingTalk::new`, `Feishu::new` | `Result<_, Error>`; `Clone`, not `==` |
| `WeComKeys`, not `==` | `corp`, `agent: u32`, `secret`, `private: bool`, `same_within: u32` (seconds, up to 14,400), `push_token`, `push_key` (43 letters) |
| `DingTalkKeys`, not `==` | `app` (Client ID), `secret`, `agent: u64`, `corp` (may be empty), `push_token`, `push_key` (43 letters) |
| `FeishuKeys`, not `==` | `app`, `secret`, `ids: Ids`, `push_token`, `push_key` |
| `Ids` | `Open` (another id for every app; the default), `User` (the same for all apps of the company; needs `contact:user.employee_id:readonly`); `Copy`. Never change it later |
| `trait Office` | see below; `Send + Sync` |
| `Talk<T>` | `request(&self) -> &Request<Vec<u8>>`, `hear(&mut self, &Response<Vec<u8>>) -> Answer<T>`, `give_up(self) -> Option<T>`; `Send`, not `Clone`, not `==` |
| `Answer<T>` | `More`, `Done(T)`, `Refused(Why, Said)`, `Unknown(Said)` |
| `Said` | `code`, `text`: the office's own words, for the log |
| `Token` | `text`, `seconds: u32` |
| `Place` | `Browser` (the default), `Inside`; `Copy` |
| `Back` | `Code { code, state }`, `Denied { state }` |
| `Login` | `code`, `back` (only Feishu looks at it; must be the one of the login page), `place` |
| `Person` | `id: String`, `union`, `name`, `phone`, `email`, `number`, `title`, `picture`, `boss`: `Option<String>`, `departments: Vec<String>`, `standing: Standing` |
| `Standing` | `Active` (also if the office does not say), `Waiting` (never logged in to the office), `Stopped`, `Gone`; `Copy` |
| `Department` | `id`, `name`, `parent: Option<String>`, `leads: Vec<String>` |
| `Company` | `departments: Vec<Department>`, `people: Vec<Person>`, both by id |
| `Contact` | `Phone(String)` as `+8613800138000`, with spaces, `-`, `.` or `()` if you like; `Email(String)` |
| `Message` | `number` (1 to 64 letters, digits, `-`, `_`), `to: Vec<String>` (1 to 10,000), `what: Content` |
| `Content` | `Text(String)`, `Card(Card)`, `Picture(File)`, `File(File)` |
| `Card` | `title`, `text`, `rows: Vec<(String, String)>`, `link` (begins with `https://` or `http://`, ASCII only, up to 2,048 letters), `button`, `state: Option<State>` |
| `State` | `text`, `colour: Colour` |
| `Colour` | `Grey` (the default), `Orange`, `Green`, `Red`; `Copy` |
| `File` | `name` with its ending, up to 200 bytes, without `/`, `\`, `"` and control letters; `bytes: Vec<u8>` |
| `Sent` | `ids: Vec<String>`, `missed: Vec<Missed>` |
| `Missed` | `id`: of the person, or of the message; `why: Why`, `said: Said` |
| `Reading` | `people: Vec<Seen>`, `missed: Vec<Missed>` |
| `Seen` | `person: String`, `how: How` |
| `How` | `Read`, `Unread`, `Missed(Why)`; `Copy`. Feishu only tells who has read it |
| `Call` | `now: Timestamp`, `random: String` (16 to 32 letters and digits) |
| `Pushed` | `events: Vec<Event>`, `reply: Response<Vec<u8>>`; not `==` |
| `Event` | `id: String`, `at: Option<Timestamp>`, `what: What` |
| `What` | `Person(String)`, `PersonGone(String)`, `PersonRenamed { old, new }` (WeCom), `Departments`, `Read { person, ids }` (Feishu), `Wrote { person, text, kind, group: bool }`, `Other(String)` |

`Default` have `*Keys`, `Ids`, `Said`, `Place`, `Login`, `Person`, `Standing`, `Department`, `Company`, `Card`, `Colour`, `Sent`, `Reading`. Names without a type are `String`.

| `Office` | gives `Result<_, Error>` of |
|---|---|
| `token(&self)` | `Talk<Token>` |
| `login_page(&self, back: &str, state: &str, place: Place)` | `String`. `state`: 1 to 128 letters and digits; `back` as `link` above |
| `came_back(&self, &Uri)` | `Back`. An address or only its path and query |
| `who(&self, token: &str, &Login)` | `Talk<Person>`; often little more than `id` |
| `company(&self, token: &str, most: usize)` | `Talk<Company>` |
| `person(&self, token: &str, id: &str)` | `Talk<Option<Person>>` |
| `find(&self, token: &str, &Contact)` | `Talk<Option<String>>`: the id. At WeCom too many wrong phones shut it for a day |
| `send(&self, token: &str, &Message)` | `Talk<Sent>` |
| `change(&self, token: &str, ids: &[String], &Card)` | `Talk<Vec<Missed>>` |
| `seen(&self, token: &str, ids: &[String])` | `Talk<Reading>` |
| `take_back(&self, token: &str, ids: &[String])` | `Talk<Vec<Missed>>` |
| `events(&self, &Request<Vec<u8>>, &Call)` | `Pushed` |

`Why` is `Copy`:

| | Meaning | What to do |
|---|---|---|
| `NotFound` | no such person or message, or the app may not see or write to them | leave it |
| `Outside` | whoever logs in is not of the company, or may not use the app | say so |
| `Code` | the code of the login is wrong, used or too old | the login page again |
| `Token` | the token has ended | a new token, then a new `Talk` |
| `Rights` | the app may not do this, its secret is wrong, or our address is not on their list | tell whoever looks after the app |
| `Often` | too much at once, or today | wait, then send the same request of the same `Talk` |
| `Many` | more people than `most` | ask whether that can be |
| `Wrong` | something else | read `Said` |
| `Unsure`, `Untried` | only in what `give_up` gives: they may have the message; it was never sent to them | |

`Unknown` is no answer that can be read, or an office in trouble: send the same request of the same `Talk` again.

`Error` is `Copy`; `error.code()` is its name, and `to_string()` adds the field:

| Code | Variant | Meaning |
|---|---|---|
| `not_offered` | `NotOffered(&'static str)` | the office has no such thing: `login_page`, `change`, `seen` or `email` |
| `bad_key` | `BadKey(&'static str)` | a key that cannot be right: which. `push_key` also if there is none and something was pushed |
| `bad_field` | `BadField(&'static str)` | something that cannot be so: which |
| `bad_signature` | `BadSignature` | it does not come from the office, or was changed |
| `not_ours` | `NotOurs` | signed, but for another company or app |
| `damaged` | `Damaged` | it cannot be read |

## Limits

The offices have limits of their own that change; `Often` tells. A `Talk` holds the message and the file in memory while it goes on, `company` everybody read so far. All takes time in proportion to its input: here, without the network, 50,000 people in 1,000 departments took 0.4 s and 67 MB, a card to 10,000 people 0.06 s and 6 MB (one core of an Intel i5-12450H). Limit the size of what is pushed to you before you read it; 1 MB is plenty. Nothing is worth keeping but the token.

## Made with

`http` for requests, `serde_json`, `quick-xml` for WeCom, `aws-lc-rs` for the encryption and signatures, `base64`, `jiff`. The SDKs of the offices bring their own network clients, and there is none for all three.

## Tested

With the encrypted examples in the documents of WeCom and Feishu and in the example code of DingTalk, and with answers and events as they are documented. **Not yet with a real company at any of them.**

Apache-2.0.
