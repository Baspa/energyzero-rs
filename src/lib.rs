//! Unofficial async client for [EnergyZero](https://www.energyzero.nl/)'s dynamic energy prices.
//!
//! EnergyZero publishes the dynamic (day-ahead) electricity and gas prices of the Dutch market
//! through a public API that needs no API key. This crate wraps it with typed queries, typed
//! prices, and helpers to find the current, lowest, highest, or average price. It's a Rust port
//! of the PHP package [`baspa/energyzero-php-api`](https://github.com/Baspa/energyzero-php-api)
//! v3.1.0.
//!
//! **This crate is not affiliated with or endorsed by EnergyZero.** The API is undocumented
//! and may change without notice.
//!
//! # Example
//!
//! ```no_run
//! use energyzero::jiff::civil::date;
//! use energyzero::{EnergyType, EnergyZero, Interval, PriceOptions, PriceQuery, PriceType};
//!
//! # async fn run() -> energyzero::Result<()> {
//! let client = EnergyZero::new()?;
//!
//! // The price of the current hour (electricity market price with VAT).
//! let now = client.current_price(PriceOptions::new()).await?;
//! println!("Now: €{:.4}/kWh", now.price);
//!
//! // Quarter-hour all-in prices with VAT for a day.
//! let query = PriceQuery::day(date(2026, 11, 13))
//!     .interval(Interval::Quarter)
//!     .price_type(PriceType::AllInWithVat);
//! let prices = client.energy_prices(query).await?;
//!
//! // One response answers several questions.
//! let cheapest = prices.valley(3);
//! let average = prices.average();
//! let expensive = prices.above(0.30);
//!
//! // Today's gas price: one price per gas day, from 06:00 to 06:00.
//! let gas = client.gas_prices(PriceQuery::today()).await?;
//! # Ok(())
//! # }
//! ```
//!
//! # Dates and time zones
//!
//! The API serves Dutch days (`Europe/Amsterdam`); its timestamps are UTC. A [`PriceQuery`]
//! covers whole calendar days in the client's time zone, `Europe/Amsterdam` by default, so
//! 13 November 2026 runs from `2026-11-12T23:00:00Z` up to `2026-11-13T23:00:00Z`. Daylight
//! saving time is handled: the day the clocks go back has 25 hours. [`Price::start`] and
//! [`Price::end`] are exact [`jiff::Timestamp`]s; convert them with [`Price::start_in`] to
//! show local times.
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
pub use crate::query::{PriceOptions, PriceQuery};
pub use crate::types::{EnergyType, Interval, ParseEnumError, PriceType};
