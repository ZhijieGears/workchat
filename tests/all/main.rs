//! All cases.

#![allow(
    clippy::unwrap_used,
    clippy::expect_used,
    clippy::panic,
    clippy::indexing_slicing,
    reason = "a test may fail"
)]

#[cfg(feature = "wecom")]
#[cfg(feature = "dingtalk")]
#[cfg(feature = "feishu")]
mod all;
#[cfg(any(feature = "wecom", feature = "dingtalk", feature = "feishu"))]
#[cfg_attr(
    not(all(feature = "wecom", feature = "dingtalk", feature = "feishu")),
    allow(dead_code, reason = "not every office needs all of it")
)]
mod common;
#[cfg(feature = "dingtalk")]
mod dingtalk;
#[cfg(feature = "feishu")]
mod feishu;
#[cfg(feature = "wecom")]
mod wecom;
