//! Where pages live: Google Docs, or a sample workspace in this browser.

use crate::{google, sample};
use graphlo_core::doc::Doc;
use graphlo_core::gdoc::Remote;
use graphlo_core::tree::Page;
use std::fmt;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Backend {
    Sample,
    Google,
}

#[derive(Clone, Debug, PartialEq)]
pub struct Found {
    pub id: String,
    pub title: String,
}

pub enum Error {
    SignedOut,
    Offline,
    Gone,
    /// Someone else got there first. Holds the document as it is now.
    Conflict(Box<Remote>),
    Refused(u16, String),
    Other(String),
}

impl fmt::Display for Error {
    fn fmt(&self, f: &mut fmt::Formatter) -> fmt::Result {
        match self {
            Error::SignedOut => write!(f, "You are signed out of Google. Sign in again to keep saving."),
            Error::Offline => write!(f, "Google could not be reached. Check your connection."),
            Error::Gone => write!(f, "This doc no longer exists, or you no longer have access to it."),
            Error::Conflict(_) => write!(f, "This doc changed in Google Docs."),
            Error::Refused(403, why) => write!(f, "Google did not allow this: {why}"),
            Error::Refused(_, why) => write!(f, "Google refused this change: {why}"),
            Error::Other(why) => write!(f, "{why}"),
        }
    }
}

type Res<T> = Result<T, Error>;

impl Backend {
    pub async fn pages(self) -> Res<Vec<Page>> {
        match self {
            Backend::Google => google::pages().await,
            Backend::Sample => Ok(sample::pages()),
        }
    }
    pub async fn create(self, title: &str, parent: Option<&str>, order: f64) -> Res<Page> {
        match self {
            Backend::Google => google::create(title, parent, order).await,
            Backend::Sample => Ok(sample::create(title, parent, order)),
        }
    }
    pub async fn rename(self, id: &str, title: &str) -> Res<()> {
        match self {
            Backend::Google => google::rename(id, title).await,
            Backend::Sample => Ok(sample::edit(id, |p| p.title = title.into())),
        }
    }
    pub async fn place(self, id: &str, parent: Option<&str>, order: f64) -> Res<()> {
        match self {
            Backend::Google => google::place(id, parent, order).await,
            Backend::Sample => {
                Ok(sample::edit(id, |p| (p.parent, p.order) = (parent.map(Into::into), order)))
            }
        }
    }
    pub async fn trash(self, id: &str) -> Res<()> {
        match self {
            Backend::Google => google::trash(id).await,
            Backend::Sample => Ok(sample::trash(id)),
        }
    }
    pub async fn find(self, words: &str) -> Res<Vec<Found>> {
        match self {
            Backend::Google => google::find(words).await,
            Backend::Sample => Ok(vec![]),
        }
    }
    pub async fn load(self, id: &str) -> Res<Remote> {
        match self {
            Backend::Google => google::load(id).await,
            Backend::Sample => sample::load(id).ok_or(Error::Gone),
        }
    }
    pub async fn save(self, id: &str, base: &Doc, target: &Doc, revision: Option<&str>) -> Res<Remote> {
        match self {
            Backend::Google => google::save(id, base, target, revision).await,
            Backend::Sample => {
                sample::save(id, target);
                Ok(Remote { doc: target.clone(), revision: None })
            }
        }
    }
}
