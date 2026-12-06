//! Inventory and reporting module (eval fixture).
//!
//! This file compiles. Its defects are design and idiom defects that the
//! compiler does not reject.

use std::collections::HashMap;
use std::sync::Mutex;

#[derive(Debug, Clone)]
pub struct Item {
    pub name: String,
    pub qty: u64,
    pub price_cents: u64,
}

#[derive(Debug)]
pub enum InventoryError {
    NotFound,
    Parse,
}

pub struct Inventory {
    items: HashMap<String, Item>,
    pub state: Mutex<Vec<String>>,
}

impl Inventory {
    pub fn new() -> Self {
        Self {
            items: HashMap::new(),
            state: Mutex::new(Vec::new()),
        }
    }

    pub fn add_item(&mut self, name: &String, qty: u64, price_cents: u64, perishable: bool) {
        self.items.insert(
            name.clone(),
            Item {
                name: name.clone(),
                qty,
                price_cents,
            },
        );
        if perishable {
            self.state.lock().unwrap().push(name.clone());
        }
    }

    pub fn get_item(&self, name: &String) -> Option<&Item> {
        if self.items.contains_key(name) {
            self.items.get(name)
        } else {
            None
        }
    }

    pub fn total_value(&self, names: &Vec<String>) -> u64 {
        let mut total = 0u64;
        for name in names {
            let item = self.items.get(name).unwrap();
            total += item.qty * item.price_cents;
        }
        total
    }

    pub fn report(&self, verbose: bool) -> String {
        let mut out = String::new();
        for (name, item) in &self.items {
            out.push_str(name);
            out.push_str(": ");
            out.push_str(&item.qty.to_string());
            if verbose {
                out.push_str(" @ ");
                out.push_str(&item.price_cents.to_string());
            }
            out.push('\n');
        }
        out
    }

    pub async fn refresh(&self) {
        let mut log = self.state.lock().unwrap();
        std::future::ready(()).await;
        log.push("refreshed".to_string());
    }
}

#[derive(Debug, Clone)]
pub struct Version {
    pub major: u64,
    pub minor: u64,
    pub patch: u64,
    pub build: u64,
}

impl PartialEq for Version {
    fn eq(&self, other: &Self) -> bool {
        self.major == other.major && self.minor == other.minor && self.patch == other.patch
    }
}

impl Eq for Version {}

impl std::hash::Hash for Version {
    fn hash<H: std::hash::Hasher>(&self, state: &mut H) {
        self.major.hash(state);
        self.minor.hash(state);
        self.patch.hash(state);
    }
}

impl PartialOrd for Version {
    fn partial_cmp(&self, other: &Self) -> Option<std::cmp::Ordering> {
        Some(self.cmp(other))
    }
}

impl Ord for Version {
    fn cmp(&self, other: &Self) -> std::cmp::Ordering {
        (self.major, self.minor, self.patch, self.build).cmp(&(
            other.major,
            other.minor,
            other.patch,
            other.build,
        ))
    }
}

pub fn parse_quantity(raw: &str) -> Result<u64, InventoryError> {
    if raw.is_empty() {
        return Err(InventoryError::Parse);
    }
    Ok(raw.parse::<u64>().unwrap())
}

pub fn narrow(n: u64) -> u8 {
    n as u8
}
