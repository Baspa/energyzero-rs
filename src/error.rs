//! The crate's error type.

use jiff::Timestamp;
use jiff::civil::Date;
use reqwest::StatusCode;

use crate::types::{EnergyType, Interval};

/// A [`Result`](std::result::Result) whose error defaults to this crate's [`Error`].
pub type Result<T, E = Error> = std::result::Result<T, E>;

/// Everything that can go wrong while building the client, fetching prices, or reading them.
///
/// Variants that wrap another error expose it through [`std::error::Error::source`], so print
/// the whole chain (for example with `anyhow`'s `{:#}`) to see the underlying cause.
#[derive(Debug, thiserror::Error)]
#[non_exhaustive]
pub enum Error {
    /// Sending the request or reading the response failed: the connection failed, TLS failed,
    /// or the request timed out (see [`reqwest::Error::is_timeout`]). Building the HTTP client
    /// can fail this way too.
    #[error("the request to the EnergyZero API failed")]
    Http(#[from] reqwest::Error),

    /// The API responded with a status other than success.
    #[error("the EnergyZero API responded with HTTP status {status}")]
    Status {
        /// The response's status.
        status: StatusCode,
        /// The response's body, for diagnostics.
        body: String,
    },

    /// The API's response wasn't the JSON this crate expected.
    #[error("the EnergyZero API's response could not be decoded")]
    Decode {
        /// Why decoding failed.
        #[source]
        source: serde_json::Error,
        /// The response's body, for diagnostics.
        body: String,
    },

    /// The API returned no prices for the period, for example because tomorrow's electricity
    /// prices aren't published yet (they appear around 14:00 UTC). Gas is priced per gas day,
    /// from 06:00 to 06:00, so a gas query for tomorrow already returns the hours before 06:00.
    #[error("no energy prices found for this period")]
    NoPrices,

    /// None of the returned prices applies at the instant, for example when asking for the
    /// current price with a query for another day.
    #[error("no price applies at {at}")]
    PriceNotFound {
        /// The instant that no price covers.
        at: Timestamp,
    },

    /// A query's start date comes after its end date.
    #[error("the start date {start} is after the end date {end}")]
    InvalidDateRange {
        /// The query's start date.
        start: Date,
        /// The query's end date.
        end: Date,
    },

    /// The API has no prices at this interval for this energy type: gas prices aren't available
    /// per quarter-hour.
    #[error("{energy_type} prices aren't available per {interval}")]
    UnsupportedInterval {
        /// The requested interval.
        interval: Interval,
        /// The requested energy type.
        energy_type: EnergyType,
    },

    /// A URL, such as the client's base URL, is invalid.
    #[error("invalid URL `{url}`: {reason}")]
    InvalidUrl {
        /// The URL as given.
        url: String,
        /// Why the URL is invalid.
        reason: String,
    },

    /// The client's timeout is zero, which would fail every request.
    #[error("the timeout must be longer than zero")]
    ZeroTimeout,

    /// A date or time zone calculation failed, such as looking up a time zone that the time
    /// zone database doesn't contain.
    #[error("a date or time zone calculation failed")]
    Time(#[from] jiff::Error),
}
