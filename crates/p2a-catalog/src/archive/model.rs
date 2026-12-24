//! Raw parsed structures produced by in-memory AWS Architecture Icons archive extraction.

use std::collections::{BTreeMap, HashMap};

#[derive(Debug)]
pub(crate) struct ParsedService {
    pub slug: String,
    pub name: String,
    pub category: String,
    pub size: u32,
    pub content: Vec<u8>,
}

#[derive(Debug)]
pub(crate) struct ParsedResource {
    pub raw: String,
    pub slug: String,
    pub category: String,
    pub content: Vec<u8>,
}

#[derive(Debug)]
pub(crate) struct ParsedGroup {
    pub slug: String,
    pub name: String,
    pub content: Vec<u8>,
}

#[derive(Debug, Default)]
pub(crate) struct ParsedArchiveData {
    pub raw_categories: BTreeMap<String, (String, Vec<u8>)>,
    pub service_best: BTreeMap<String, ParsedService>,
    pub raw_resources: Vec<ParsedResource>,
    pub dark_resources: HashMap<String, Vec<u8>>,
    pub raw_groups: Vec<ParsedGroup>,
    pub dark_groups: HashMap<String, Vec<u8>>,
}
