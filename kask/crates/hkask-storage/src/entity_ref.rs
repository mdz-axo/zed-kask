//! `EntityRef` — the identity of an h_mem entity.
//!
//! The relational h_mem row (`hmems.entity`) and its embedding row
//! (`embeddings.entity_ref`) share no foreign key; recall joins them on
//! this one string. `EntityRef` makes the two ends of that join the same
//! type so a mismatched construction is a compile error rather than a
//! silent recall miss.
//!
//! Invariants: non-empty (a programming error to violate, hence an assert);
//! case-sensitive byte equality (callers key on exact bytes, e.g.
//! `curator:thread:{id}`). Serialized as plain TEXT in SQL and as a bare
//! string in JSON — the on-disk shape is unchanged by the newtype.

use rusqlite::types::{FromSql, FromSqlResult, ToSql, ToSqlOutput, ValueRef};
use std::fmt;

/// Whether an entity key is in canonical form: lowercase `[a-z0-9:._-]+`
/// (no spaces, pipes, or uppercase). This is the universal charset floor for
/// every h_mem write, enforced by `HMemStore` regardless of which crate or
/// receiver binding constructs the store. MemoryStore adds the
/// curator-specific retired `skill:`-prefix rule on top.
///
/// Dots are allowed because corpus entity refs embed source file names
/// (`corpus:researcher:consolidated:river.txt:0`); a file extension is data,
/// not drift. The live drift classes were pipes, spaces, and uppercase.
pub fn is_canonical_entity_key(entity: &str) -> bool {
    !entity.is_empty()
        && entity.bytes().all(|b| {
            b.is_ascii_lowercase() || b.is_ascii_digit() || matches!(b, b':' | b'_' | b'-' | b'.')
        })
}

/// A validated, non-empty entity identifier shared by h_mem rows and
/// embeddings. `From<&str>`/`From<String>` are provided for call sites that
/// already hold an owned-or-borrowed string; they are the same check as
/// [`EntityRef::new`].
#[derive(
    Debug, Clone, PartialEq, Eq, PartialOrd, Ord, Hash, serde::Serialize, serde::Deserialize,
)]
#[serde(transparent)]
pub struct EntityRef(String);

impl EntityRef {
    /// # Panics
    /// Panics if `value` is empty — an empty entity is a bug in the caller,
    /// not a state the store represents.
    pub fn new(value: impl Into<String>) -> Self {
        let value = value.into();
        assert!(!value.is_empty(), "entity must be non-empty");
        Self(value)
    }

    /// Wraps an already-validated, non-empty identifier without re-checking.
    /// Reserved for values that came out of this store.
    pub(crate) fn from_stored(value: String) -> Self {
        Self(value)
    }

    pub fn as_str(&self) -> &str {
        &self.0
    }

    pub fn starts_with(&self, prefix: &str) -> bool {
        self.0.starts_with(prefix)
    }
}

impl fmt::Display for EntityRef {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.0)
    }
}

impl std::ops::Deref for EntityRef {
    type Target = str;
    fn deref(&self) -> &str {
        &self.0
    }
}

impl AsRef<str> for EntityRef {
    fn as_ref(&self) -> &str {
        &self.0
    }
}

impl From<&str> for EntityRef {
    fn from(value: &str) -> Self {
        Self::new(value)
    }
}

impl From<String> for EntityRef {
    fn from(value: String) -> Self {
        Self::new(value)
    }
}

impl From<&String> for EntityRef {
    fn from(value: &String) -> Self {
        Self::new(value.clone())
    }
}

impl From<&EntityRef> for EntityRef {
    fn from(value: &EntityRef) -> Self {
        value.clone()
    }
}

impl From<EntityRef> for String {
    fn from(value: EntityRef) -> Self {
        value.0
    }
}

impl PartialEq<str> for EntityRef {
    fn eq(&self, other: &str) -> bool {
        self.0 == other
    }
}

impl PartialEq<&str> for EntityRef {
    fn eq(&self, other: &&str) -> bool {
        self.0 == *other
    }
}

impl PartialEq<String> for EntityRef {
    fn eq(&self, other: &String) -> bool {
        self.0 == *other
    }
}

impl PartialEq<&String> for EntityRef {
    fn eq(&self, other: &&String) -> bool {
        self.0 == **other
    }
}

impl ToSql for EntityRef {
    fn to_sql(&self) -> rusqlite::Result<ToSqlOutput<'_>> {
        self.0.as_str().to_sql()
    }
}

impl FromSql for EntityRef {
    fn column_result(value: ValueRef<'_>) -> FromSqlResult<Self> {
        let text = String::column_result(value)?;
        Ok(Self::from_stored(text))
    }
}
