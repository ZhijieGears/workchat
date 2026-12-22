#![cfg_attr(
    all(feature = "wecom", feature = "dingtalk", feature = "feishu"),
    doc = include_str!("../README.md")
)]
#![cfg_attr(
    not(all(feature = "wecom", feature = "dingtalk", feature = "feishu")),
    doc = "The chat a company works with: logins, people, messages."
)]
#![cfg_attr(
    not(all(feature = "wecom", feature = "dingtalk", feature = "feishu")),
    allow(dead_code, unused_imports, reason = "each office needs only a part")
)]

#[cfg(feature = "dingtalk")]
mod dingtalk;
mod error;
#[cfg(feature = "feishu")]
mod feishu;
mod kinds;
#[cfg(any(feature = "wecom", feature = "dingtalk"))]
mod seal;
#[cfg(feature = "wecom")]
mod wecom;
mod wire;

#[cfg(feature = "dingtalk")]
pub use dingtalk::{DingTalk, DingTalkKeys};
pub use error::Error;
#[cfg(feature = "feishu")]
pub use feishu::{Feishu, FeishuKeys, Ids};
pub use kinds::{
    Answer, Back, Call, Card, Colour, Company, Contact, Content, Department, Event, File, How,
    Login, Message, Missed, Office, Person, Place, Pushed, Reading, Said, Seen, Sent, Standing,
    State, Talk, Token, What, Why,
};
#[cfg(feature = "wecom")]
pub use wecom::{WeCom, WeComKeys};
