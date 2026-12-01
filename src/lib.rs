//! Unofficial async client for [EnergyZero](https://www.energyzero.nl/)'s dynamic energy prices.
//!
//! This crate is not affiliated with EnergyZero.

#![warn(missing_docs)]
#![cfg_attr(docsrs, feature(doc_cfg))]

mod model;
mod types;

pub use jiff;

pub use crate::model::{EnergyPrices, Price};
pub use crate::types::{EnergyType, Interval, ParseEnumError};
