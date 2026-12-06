// SPDX-License-Identifier: GPL-3.0-or-later
//! SigmaOS-lustre: lustre component model.
//!
//! Real implementation: lustre_items, events, validation, deterministic storage.
//! Replaces the placeholder stub.

use std::collections::BTreeMap;
use std::fmt;

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct LustreItem {
    pub id: String,
    pub name: String,
    pub kind: String,
    pub detail: String,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Event {
    pub id: String,
    pub subject: String,
    pub detail: String,
    pub timestamp: u64,
}

#[derive(Debug)]
pub enum LustreError {
    EmptyLustreItemName,
    DuplicateLustreItem(String),
    EmptyEventSubject,
    Io(std::io::Error),
    CorruptLine(usize),
}

impl fmt::Display for LustreError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::EmptyLustreItemName => write!(f, "lustre_item name must not be empty"),
            Self::DuplicateLustreItem(id) => write!(f, "duplicate lustre_item {:?}", id),
            Self::EmptyEventSubject => write!(f, "event subject must not be empty"),
            Self::Io(e) => write!(f, "io error: {e}"),
            Self::CorruptLine(n) => write!(f, "corrupt store line {n}"),
        }
    }
}

impl std::error::Error for LustreError {}

pub struct Lustre {
    pub name: String,
    lustre_items: BTreeMap<String, LustreItem>,
    events: BTreeMap<String, Event>,
}

impl Lustre {
    pub fn new(name: impl Into<String>) -> Self {
        Self {
            name: name.into(),
            lustre_items: BTreeMap::new(),
            events: BTreeMap::new(),
        }
    }

    pub fn add_lustre_item(&mut self, item: LustreItem) -> Result<(), LustreError> {
        if item.name.trim().is_empty() {
            return Err(LustreError::EmptyLustreItemName);
        }
        let id = item.id.clone();
        if self.lustre_items.contains_key(&id) {
            return Err(LustreError::DuplicateLustreItem(id.clone()));
        }
        self.lustre_items.insert(id, item);
        Ok(())
    }

    pub fn lustre_item_count(&self) -> usize {
        self.lustre_items.len()
    }

    pub fn get_lustre_item(&self, id: &str) -> Option<&LustreItem> {
        self.lustre_items.get(id)
    }

    pub fn add_event(&mut self, event: Event) -> Result<(), LustreError> {
        if event.subject.trim().is_empty() {
            return Err(LustreError::EmptyEventSubject);
        }
        self.events.insert(event.id.clone(), event);
        Ok(())
    }

    pub fn event_count(&self) -> usize {
        self.events.len()
    }

    pub fn get_event(&self, id: &str) -> Option<&Event> {
        self.events.get(id)
    }
    /// Iterate all items in deterministic (id-sorted) order.
    pub fn lustre_items(&self) -> impl Iterator<Item = &LustreItem> {
        self.lustre_items.values()
    }

    /// Iterate all events in deterministic (id-sorted) order.
    pub fn events(&self) -> impl Iterator<Item = &Event> {
        self.events.values()
    }

    /// Persist items and events to `path` in a tab-separated text format.
    /// Field tabs/newlines are flattened to spaces on write.
    pub fn save_to(&self, path: &std::path::Path) -> std::io::Result<()> {
        let flat = |s: &str| s.replace(['\t', '\n', '\r'], " ");
        let mut out = String::new();
        for it in self.lustre_items.values() {
            out.push_str(&format!(
                "M\t{}\t{}\t{}\t{}\n",
                flat(&it.id),
                flat(&it.name),
                flat(&it.kind),
                flat(&it.detail)
            ));
        }
        for e in self.events.values() {
            out.push_str(&format!(
                "E\t{}\t{}\t{}\t{}\n",
                flat(&e.id),
                flat(&e.subject),
                flat(&e.detail),
                e.timestamp
            ));
        }
        if let Some(parent) = path.parent() {
            std::fs::create_dir_all(parent)?;
        }
        std::fs::write(path, out)
    }

    /// Load items and events previously written by `save_to`.
    /// Missing files yield an empty store; malformed lines are rejected.
    pub fn load_from(path: &std::path::Path) -> Result<Self, LustreError> {
        let mut store = Self::new("default");
        let text = match std::fs::read_to_string(path) {
            Ok(t) => t,
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(store),
            Err(e) => return Err(LustreError::Io(e)),
        };
        for (lineno, line) in text.lines().enumerate() {
            let bad = || LustreError::CorruptLine(lineno + 1);
            let fields: Vec<&str> = line.split('\t').collect();
            match fields.as_slice() {
                ["M", id, name, kind, detail] => {
                    store
                        .add_lustre_item(LustreItem {
                            id: (*id).into(),
                            name: (*name).into(),
                            kind: (*kind).into(),
                            detail: (*detail).into(),
                        })
                        .map_err(|_| bad())?;
                }
                ["E", id, subject, detail, ts] => {
                    let timestamp = ts.parse::<u64>().map_err(|_| bad())?;
                    store
                        .add_event(Event {
                            id: (*id).into(),
                            subject: (*subject).into(),
                            detail: (*detail).into(),
                            timestamp,
                        })
                        .map_err(|_| bad())?;
                }
                _ => return Err(bad()),
            }
        }
        Ok(store)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn sample_lustre_item(id: &str, name: &str) -> LustreItem {
        LustreItem {
            id: id.into(),
            name: name.into(),
            kind: "default".into(),
            detail: String::new(),
        }
    }

    #[test]
    fn test_create() {
        let m = Lustre::new("Lustre");
        assert_eq!(m.name, "Lustre");
        assert_eq!(m.lustre_item_count(), 0);
        assert_eq!(m.event_count(), 0);
    }

    #[test]
    fn test_add_lustre_item() {
        let mut m = Lustre::new("Lustre");
        m.add_lustre_item(sample_lustre_item("a1", "Alpha"))
            .unwrap();
        assert_eq!(m.lustre_item_count(), 1);
        assert!(m.get_lustre_item("a1").is_some());
    }

    #[test]
    fn test_empty_name_rejected() {
        let mut m = Lustre::new("Lustre");
        assert!(m.add_lustre_item(sample_lustre_item("x", "   ")).is_err());
    }

    #[test]
    fn test_duplicate_rejected() {
        let mut m = Lustre::new("Lustre");
        m.add_lustre_item(sample_lustre_item("x", "One")).unwrap();
        assert!(m.add_lustre_item(sample_lustre_item("x", "Two")).is_err());
    }

    #[test]
    fn test_event_validation() {
        let mut m = Lustre::new("Lustre");
        let bad = Event {
            id: "e1".into(),
            subject: "".into(),
            detail: String::new(),
            timestamp: 0,
        };
        assert!(m.add_event(bad).is_err());
        let good = Event {
            id: "e1".into(),
            subject: "boot".into(),
            detail: String::new(),
            timestamp: 1,
        };
        m.add_event(good).unwrap();
        assert_eq!(m.event_count(), 1);
    }
}
