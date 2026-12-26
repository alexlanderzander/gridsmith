//! A small, strict XML layer over quick-xml. Document type declarations are refused,
//! so entity tricks such as "billion laughs" have nothing to work with.

use quick_xml::events::{BytesStart, Event};
use quick_xml::{Reader, XmlVersion};

pub enum Ev<'a> {
    /// `empty` elements such as <x/> have no matching Close.
    Open { tag: BytesStart<'a>, empty: bool },
    Close(String),
    Text(String),
    End,
}

pub struct Xml<'a> {
    reader: Reader<&'a [u8]>,
    depth: u32,
}

const BAD: &str = "Part of this file is damaged and can't be read.";

impl<'a> Xml<'a> {
    pub fn new(s: &'a str) -> Self {
        Xml { reader: Reader::from_str(s.trim_start_matches('\u{feff}')), depth: 0 }
    }
    pub fn next(&mut self) -> Result<Ev<'a>, String> {
        loop {
            return Ok(match self.reader.read_event().map_err(|_| BAD)? {
                Event::Start(tag) => {
                    self.depth += 1;
                    if self.depth > 256 {
                        return Err(BAD.into());
                    }
                    Ev::Open { tag, empty: false }
                }
                Event::Empty(tag) => Ev::Open { tag, empty: true },
                Event::End(e) => {
                    self.depth = self.depth.saturating_sub(1);
                    Ev::Close(text(e.local_name().as_ref()))
                }
                Event::Text(t) => Ev::Text(t.xml10_content().into_owned()),
                Event::CData(t) => Ev::Text(t.xml10_content().into_owned()),
                Event::GeneralRef(r) => {
                    let c = if r.is_char_ref() {
                        r.resolve_char_ref().map_err(|_| BAD)?.ok_or(BAD)?
                    } else {
                        match text(r.as_ref()).as_str() {
                            "amp" => '&',
                            "lt" => '<',
                            "gt" => '>',
                            "quot" => '"',
                            "apos" => '\'',
                            _ => return Err(BAD.into()),
                        }
                    };
                    Ev::Text(c.to_string())
                }
                Event::DocType(_) => {
                    return Err("This file contains a document type declaration, which isn't allowed for safety.".into())
                }
                Event::Eof => Ev::End,
                _ => continue,
            });
        }
    }
}

fn text(b: impl AsRef<[u8]>) -> String {
    String::from_utf8_lossy(b.as_ref()).into_owned()
}

pub fn name(tag: &BytesStart) -> String {
    text(tag.local_name().as_ref())
}

/// Attribute value by name, ignoring any namespace prefix.
pub fn attr(tag: &BytesStart, key: &str) -> Option<String> {
    tag.attributes()
        .flatten()
        .find(|a| text(a.key.local_name().as_ref()) == key)
        .and_then(|a| a.normalized_value(XmlVersion::Implicit1_0).ok().map(|v| v.into_owned()))
}

pub fn attr_num<T: std::str::FromStr>(tag: &BytesStart, key: &str) -> Option<T> {
    attr(tag, key)?.parse().ok()
}

/// A true/false attribute; `default` applies when it's missing.
pub fn flag(tag: &BytesStart, key: &str, default: bool) -> bool {
    attr(tag, key).map_or(default, |v| v == "1" || v == "true")
}

/// Undoes Excel's _x000D_ escapes for characters XML can't hold.
pub fn unescape(s: &str) -> String {
    if !s.contains("_x") {
        return s.to_string();
    }
    let mut out = String::with_capacity(s.len());
    let mut rest = s;
    while let Some(i) = rest.find("_x") {
        out.push_str(&rest[..i]);
        let code = rest.get(i + 2..i + 6).filter(|_| rest.as_bytes().get(i + 6) == Some(&b'_'));
        match code.and_then(|h| u32::from_str_radix(h, 16).ok()).and_then(char::from_u32) {
            Some(c) => {
                if c != '\r' {
                    out.push(c);
                }
                rest = &rest[i + 7..];
            }
            None => {
                out.push_str("_x");
                rest = &rest[i + 2..];
            }
        }
    }
    out + rest
}
