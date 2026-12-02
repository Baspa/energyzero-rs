//! Unofficial async client for [EnergyZero](https://www.energyzero.nl/)'s dynamic energy prices.
//!
//! EnergyZero publishes the dynamic (day-ahead) electricity and gas prices of the Dutch market
//! through a public API that needs no API key. This crate wraps it with typed queries, typed
//! responses, and helpers to find the current, lowest, highest, or average price. It's a Rust
//! port of the PHP package [`baspa/energyzero-php-api`](https://github.com/Baspa/energyzero-php-api).
//!
//! **This crate is not affiliated with or endorsed by EnergyZero.** The API is undocumented
//! and may change without notice.
//!
//! # Example
//!
//! ```no_run
//! use energyzero::jiff::civil::date;
//! use energyzero::{EnergyType, EnergyZero, Interval, PriceQuery};
//!
//! # async fn run() -> energyzero::Result<()> {
//! let client = EnergyZero::new()?;
//!
//! // The price that applies right now (hourly electricity, including VAT).
//! let now = client.current_price(PriceQuery::today()).await?;
//! println!("Now: €{:.2}/kWh", now.price);
//!
//! // Quarter-hour prices for a day, without VAT.
//! let query = PriceQuery::day(date(2024, 1, 15))
//!     .interval(Interval::Quarter)
//!     .vat(false);
//! let prices = client.energy_prices(query).await?;
//!
//! // One response answers several questions.
//! let cheapest = prices.valley(3);
//! let average = prices.mean();
//! let expensive = prices.above(0.30);
//!
//! // Today's gas prices. A gas day runs from 06:00 to 06:00, so the hours before 06:00
//! // carry the previous gas day's price.
//! let gas = client.energy_prices(PriceQuery::today().energy_type(EnergyType::Gas)).await?;
//! # Ok(())
//! # }
//! ```
//!
//! # Dates and time zones
//!
//! A [`PriceQuery`] covers whole calendar days in the client's time zone, `Europe/Amsterdam`
//! by default. The client converts them to the UTC instants the API expects: 15 January 2024
//! becomes `2024-01-14T23:00:00.000Z` through `2024-01-15T22:59:59.999Z`, and daylight saving
//! time is handled. [`Price::reading_date`] is an exact [`jiff::Timestamp`]; convert it with
//! [`Price::reading_date_in`] to show local times.
//!
//! # Features
//!
//! | Feature | Enables |
//! | --- | --- |
//! | `laravel` | The `laravel` module: a service provider and config section for [Laravel Rust](https://laravel.com/rust) |
//! | `bundled-tzdb` | Bundles the time zone database, for systems without `/usr/share/zoneinfo` (such as minimal containers) |
//!
//! TLS uses [rustls](https://docs.rs/rustls); this crate never pulls in native-tls.

#![warn(missing_docs)]
#![cfg_attr(docsrs, feature(doc_cfg))]

mod client;
mod clock;
mod error;
#[cfg(feature = "laravel")]
#[cfg_attr(docsrs, doc(cfg(feature = "laravel")))]
pub mod laravel;
mod model;
mod query;
mod types;

pub use jiff;
pub use reqwest;

pub use crate::client::{
    DEFAULT_BASE_URL, DEFAULT_TIME_ZONE, DEFAULT_TIMEOUT, DEFAULT_USER_AGENT, EnergyZero,
    EnergyZeroBuilder,
};
pub use crate::clock::{Clock, SystemClock};
pub use crate::error::{Error, Result};
pub use crate::model::{EnergyPrices, Price};
pub use crate::query::PriceQuery;
pub use crate::types::{EnergyType, Interval, ParseEnumError};
