//! Just enough SVG to describe a drawing to a rasteriser.
use super::geometry::{number, round};
use std::fmt::Write;

pub fn hex(rgb: u32) -> String {
    format!("#{rgb:06x}")
}

pub fn translate(x: f64, y: f64) -> String {
    format!("translate({} {})", number(round(x)), number(round(y)))
}

/// An element with its attributes, and whatever is inside.
pub struct Tag(String, &'static str);

impl Tag {
    pub fn new(name: &'static str) -> Self {
        Self(format!("<{name}"), name)
    }

    pub fn set(mut self, key: &str, value: impl AsRef<str>) -> Self {
        let _ = write!(self.0, " {key}=\"{}\"", value.as_ref());
        self
    }

    pub fn num(self, key: &str, value: f64) -> Self {
        self.set(key, number(value))
    }

    pub fn maybe(self, condition: bool, key: &str, value: impl AsRef<str>) -> Self {
        if condition {
            self.set(key, value)
        } else {
            self
        }
    }

    pub fn end(mut self) -> String {
        self.0.push_str("/>");
        self.0
    }

    pub fn wrap(mut self, children: impl AsRef<str>) -> String {
        let children = children.as_ref();
        if children.is_empty() {
            return self.end();
        }
        let _ = write!(self.0, ">{children}</{}>", self.1);
        self.0
    }
}
