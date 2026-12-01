//! Unofficial async client for [EnergyZero](https://www.energyzero.nl/)'s dynamic energy prices.
//!
//! This crate is not affiliated with EnergyZero.

#![warn(missing_docs)]
#![cfg_attr(docsrs, feature(doc_cfg))]

mod types;

pub use crate::types::{EnergyType, Interval, ParseEnumError};
