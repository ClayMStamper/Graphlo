//! Where docs live: at Google, or as a sample on this computer.

use crate::{google, sample};
use graphlo_core::doc::Doc;
use graphlo_core::gdoc::Book;
use std::collections::HashSet;
use std::fmt;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Backend {
    Sample,
    Google,
}

/// A Google Doc, by name.
#[derive(Clone, Debug, PartialEq)]
pub struct Found {
    pub id: String,
    pub title: String,
}

pub enum Error {
    SignedOut,
    Offline,
    Gone,
    /// Someone else got there first. Holds the doc as it is now.
    Conflict(Box<Book>),
    Refused(u16, String),
    /// Google did not take an image. The text can still be saved.
    Image(String),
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
            Error::Image(why) => write!(f, "Google Docs did not take the image, so it is not where you put it: {why}"),
            Error::Other(why) => write!(f, "{why}"),
        }
    }
}

/// One tab, before and after.
#[derive(Clone, Copy)]
pub struct Edit<'a> {
    pub base: &'a Doc,
    pub target: &'a Doc,
    /// The images that were deleted on purpose.
    pub gone: &'a HashSet<String>,
}
pub type Renamed = (String, String);

type Res<T> = Result<T, Error>;

impl Backend {
    pub async fn docs(self, words: &str) -> Res<Vec<Found>> {
        match self {
            Backend::Google => google::docs(words).await,
            Backend::Sample => Ok(vec![sample::found()]),
        }
    }
    pub async fn create_doc(self, title: &str) -> Res<Found> {
        match self {
            Backend::Google => google::create_doc(title).await,
            Backend::Sample => Err(Error::Other("Connect Google Docs to make new docs.".into())),
        }
    }
    /// Different whenever the doc has changed.
    pub async fn modified(self, doc: &str) -> Res<String> {
        match self {
            Backend::Google => google::modified(doc).await,
            Backend::Sample => Ok(String::new()),
        }
    }
    pub async fn load(self, doc: &str) -> Res<Book> {
        match self {
            Backend::Google => google::load(doc).await,
            Backend::Sample => Ok(sample::load()),
        }
    }
    /// Also returns the images that got a new name: their old and new keys.
    pub async fn save(self, doc: &str, tab: &str, edit: Edit<'_>, revision: Option<&str>) -> Res<(Book, Vec<Renamed>)> {
        match self {
            Backend::Google => google::save(doc, tab, edit, revision).await,
            Backend::Sample => Ok((sample::save(tab, edit.target), vec![])),
        }
    }
    /// Puts an image where Google Docs can take it from. Returns the temporary
    /// doc that it is in, and its address.
    pub async fn stage(self, image: &web_sys::Blob) -> Res<(String, String)> {
        match self {
            Backend::Google => google::stage(image).await,
            Backend::Sample => Err(Error::Other("Connect Google Docs to add images.".into())),
        }
    }
    /// Sends one of the requests in `graphlo_core::comments`.
    pub async fn annotate(self, doc: &str, request: serde_json::Value, revision: Option<&str>) -> Res<()> {
        match self {
            Backend::Google => google::annotate(doc, request, revision).await,
            Backend::Sample => Err(Error::Other("Connect Google Docs to use comments.".into())),
        }
    }
    /// Returns the new tab's id.
    pub async fn add(self, doc: &str, title: &str, parent: Option<&str>, index: usize) -> Res<String> {
        match self {
            Backend::Google => google::add(doc, title, parent, index).await,
            Backend::Sample => Ok(sample::add(title, parent)),
        }
    }
    pub async fn rename(self, doc: &str, tab: &str, title: &str) -> Res<()> {
        match self {
            Backend::Google => google::rename(doc, tab, title).await,
            Backend::Sample => {
                sample::rename(tab, title);
                Ok(())
            }
        }
    }
    pub async fn place(self, doc: &str, tab: &str, parent: Option<&str>, index: usize) -> Res<()> {
        match self {
            Backend::Google => google::place(doc, tab, parent, index).await,
            Backend::Sample => {
                sample::place(tab, parent, index);
                Ok(())
            }
        }
    }
    pub async fn delete(self, doc: &str, tab: &str) -> Res<()> {
        match self {
            Backend::Google => google::delete(doc, tab).await,
            Backend::Sample => {
                sample::delete(tab);
                Ok(())
            }
        }
    }
}
