//! The data channel (ADR 0065): `kui-channel`'s (ADR 0075, decision 3),
//! re-exported here.

pub use kui_channel::*;

mod series;
pub use series::{SeriesCache, SeriesWindow, SeriesX};
