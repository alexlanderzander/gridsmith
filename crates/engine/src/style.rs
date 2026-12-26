use serde::{Deserialize, Serialize};
use std::collections::HashMap;

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Border {
    /// thin, medium, thick, dashed, dotted or double
    pub style: String,
    pub color: String,
}

#[derive(Clone, Debug, PartialEq, Default, Serialize, Deserialize)]
#[serde(default)]
pub struct Borders {
    pub top: Option<Border>,
    pub right: Option<Border>,
    pub bottom: Option<Border>,
    pub left: Option<Border>,
}

/// How a cell looks. Colours are "#rrggbb"; None means the default.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Style {
    pub bold: bool,
    pub italic: bool,
    pub underline: bool,
    pub strike: bool,
    pub font: String,
    pub size: f64,
    pub color: Option<String>,
    pub fill: Option<String>,
    /// left, center or right; None aligns by content type
    pub align: Option<String>,
    /// top, middle or bottom
    pub valign: Option<String>,
    pub wrap: bool,
    pub num_fmt: String,
    pub borders: Borders,
}

impl Default for Style {
    fn default() -> Self {
        Style {
            bold: false,
            italic: false,
            underline: false,
            strike: false,
            font: "Calibri".into(),
            size: 11.0,
            color: None,
            fill: None,
            align: None,
            valign: None,
            wrap: false,
            num_fmt: "General".into(),
            borders: Borders::default(),
        }
    }
}

/// Every distinct style is stored once; cells hold its index. Index 0 is the default.
#[derive(Clone, Debug)]
pub struct Styles {
    list: Vec<Style>,
    index: HashMap<String, u32>,
}

impl Default for Styles {
    fn default() -> Self {
        let mut s = Styles { list: Vec::new(), index: HashMap::new() };
        s.add(Style::default());
        s
    }
}

impl Styles {
    pub fn add(&mut self, s: Style) -> u32 {
        let key = serde_json::to_string(&s).expect("styles always serialize");
        if let Some(i) = self.index.get(&key) {
            return *i;
        }
        let i = self.list.len() as u32;
        self.list.push(s);
        self.index.insert(key, i);
        i
    }
    pub fn get(&self, i: u32) -> &Style {
        self.list.get(i as usize).unwrap_or(&self.list[0])
    }
    pub fn all(&self) -> &[Style] {
        &self.list
    }
    /// Returns the style that results from changing some fields of an existing one.
    pub fn patch(&mut self, base: u32, patch: &serde_json::Map<String, serde_json::Value>) -> Result<u32, String> {
        let mut v = serde_json::to_value(self.get(base)).map_err(|e| e.to_string())?;
        let obj = v.as_object_mut().expect("a style is an object");
        for (k, x) in patch {
            if !obj.contains_key(k) {
                return Err(format!("Unknown formatting option: {k}"));
            }
            obj.insert(k.clone(), x.clone());
        }
        let s: Style = serde_json::from_value(v).map_err(|_| "That formatting isn't valid.".to_string())?;
        if !(1.0..=409.0).contains(&s.size) {
            return Err("Font size must be between 1 and 409.".into());
        }
        Ok(self.add(s))
    }
}
