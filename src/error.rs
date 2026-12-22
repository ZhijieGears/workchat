use std::fmt;

/// Why something could not be done. [`Error::code`] is what programs go by.
///
/// What an office says to a request is never one of these: see `Answer`.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Error {
    /// The office has no such thing: which.
    NotOffered(&'static str),
    /// A key or number of ours that cannot be right: which field.
    BadKey(&'static str),
    /// Something in the message that cannot be so: which field.
    BadField(&'static str),
    /// It does not come from the office, or was changed on the way.
    BadSignature,
    /// It is signed, but meant for another company or app.
    NotOurs,
    /// It cannot be read.
    Damaged,
}

impl Error {
    /// What it is called: never changes once published.
    pub fn code(&self) -> &'static str {
        match self {
            Self::NotOffered(_) => "not_offered",
            Self::BadKey(_) => "bad_key",
            Self::BadField(_) => "bad_field",
            Self::BadSignature => "bad_signature",
            Self::NotOurs => "not_ours",
            Self::Damaged => "damaged",
        }
    }
}

impl fmt::Display for Error {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::NotOffered(what) | Self::BadKey(what) | Self::BadField(what) => {
                write!(f, "{}: {what}", self.code())
            }
            _ => f.write_str(self.code()),
        }
    }
}

impl std::error::Error for Error {}
