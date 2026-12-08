//! Embedded JSON Schemas for the six content objects and two transport
//! documents. The schemas are protocol artifacts owned by this crate.

pub const CONDITION: &str = include_str!("../schemas/condition.schema.json");
pub const OFFER: &str = include_str!("../schemas/offer.schema.json");
pub const COMMIT: &str = include_str!("../schemas/commit.schema.json");
pub const SUBMISSION: &str = include_str!("../schemas/submission.schema.json");
pub const RUBRIC_RESULT: &str = include_str!("../schemas/rubric-result.schema.json");
pub const ESCALATION: &str = include_str!("../schemas/escalation.schema.json");
pub const PRESIGNED_TX_SET: &str = include_str!("../schemas/presigned-tx-set.schema.json");
pub const ARCHIVAL_BUNDLE: &str = include_str!("../schemas/archival-bundle.schema.json");
