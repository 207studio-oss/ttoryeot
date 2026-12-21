use serde::Serialize;

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Default)]
#[serde(rename_all = "camelCase")]
pub struct RangeTag {
    pub start: u32,
    pub end: u32,
    pub tag: u32,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Default)]
#[serde(rename_all = "camelCase")]
pub struct Markpen {
    pub start: u32,
    pub end: u32,
    pub color: u32,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Default)]
#[serde(rename_all = "camelCase")]
pub struct TrackMark {
    pub start: u32,
    pub end: u32,
    pub insert: bool,
}
