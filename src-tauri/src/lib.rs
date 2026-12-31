use serde::{Deserialize, Serialize};
pub mod excel;
pub mod history;
pub mod source;
pub type Counts = [u64; 4];
#[derive(Clone, Debug, Serialize, Deserialize, PartialEq, Eq)]
#[serde(deny_unknown_fields)]
pub struct Bench {
    pub id: String,
    pub name: String,
    pub jurisdiction: String,
    pub path: String,
}
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Failure {
    pub code: String,
    pub message: String,
    pub retry_after: Option<u64>,
}
#[derive(Clone, Debug, Serialize, Deserialize, PartialEq, Eq)]
pub struct Snapshot {
    pub revision: i64,
    pub rows: Vec<Row>,
    pub groups: Vec<Group>,
}
#[derive(Clone, Debug, Serialize, Deserialize, PartialEq, Eq)]
pub struct Row {
    pub bench: Bench,
    pub counts: Option<Counts>,
    pub time: Option<i64>,
    pub stale: bool,
}
#[derive(Clone, Debug, Serialize, Deserialize, PartialEq, Eq)]
pub struct Group {
    pub name: String,
    pub members: Vec<String>,
    pub counts: Option<Counts>,
    pub earliest: Option<i64>,
    pub latest: Option<i64>,
    pub stale: bool,
}
pub mod scheduler;
pub mod update;
