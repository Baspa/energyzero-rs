//! The crate's error type.

use jiff::Timestamp;
use jiff::civil::Date;
use reqwest::StatusCode;

use crate::types::{EnergyType, Interval};

/// A [`Result`](std::result::Result) whose error defaults to this crate's [`Error`].
pub type Result<T, E = Error> = std::result::Result<T, E>;

/// Everything that can go wrong while building the client, fetching prices, or reading them.
///
/// The PHP package throws an `ApiException`, a `NoPricesException` or an
/// `InvalidArgumentException`. The variants fall into the same three groups, which
/// [`is_api`](Self::is_api), [`is_no_prices`](Self::is_no_prices) and
/// [`is_invalid_input`](Self::is_invalid_input) tell apart:
///
/// ```no_run
/// use energyzero::{EnergyZero, PriceQuery};
///
/// # async fn run() -> energyzero::Result<()> {
/// match EnergyZero::new()?.energy_prices(PriceQuery::tomorrow()).await {
///     Ok(prices) => println!("{} prices", prices.len()),
///     Err(error) if error.is_no_prices() => println!("Not published yet"),
///     Err(error) => return Err(error),
/// }
/// # Ok(())
/// # }
/// ```
///
/// Variants that wrap another error expose it through [`std::error::Error::source`], so print
/// the whole chain (for example with `anyhow`'s `{:#}`) to see the underlying cause.
#[derive(Debug, thiserror::Error)]
#[non_exhaustive]
pub enum Error {
    /// The request failed or timed out before a response arrived.
    #[error("the request to the EnergyZero API failed")]
    Http(#[from] reqwest::Error),

    /// The API responded with an unsuccessful status, other than the "no prices" answer that
    /// [`NotPublished`](Self::NotPublished) covers.
    #[error("the EnergyZero API returned HTTP {}{}", status.as_u16(), reason(message.as_deref()))]
    Status {
        /// The response's status code.
        status: StatusCode,
        /// The API's explanation, from the `message` field of its JSON error body.
        message: Option<String>,
        /// The response's body, empty when it couldn't be read.
        body: String,
    },

    /// The API answered that it has no prices for the requested date (`404 Not Found` with
    /// error code `5`), usually because they aren't published yet.
    ///
    /// [`EnergyZero::energy_prices`](crate::EnergyZero::energy_prices) treats such a day as a
    /// day without prices; only [`EnergyZero::request`](crate::EnergyZero::request) returns
    /// this error.
    #[error("the EnergyZero API has no prices{}", reason(message.as_deref()))]
    NotPublished {
        /// The API's explanation, such as "prices do not span the whole requested date".
        message: Option<String>,
    },

    /// The response's body isn't the JSON the caller expected.
    #[error("the EnergyZero API returned JSON this client can't read")]
    Decode {
        /// Why decoding failed.
        #[source]
        source: serde_json::Error,
        /// The response's body, for diagnostics.
        body: String,
    },

    /// The response is JSON, but not in the format of the API's prices, such as a missing list
    /// for the requested [`PriceType`](crate::PriceType) or a price that isn't a number.
    #[error("the EnergyZero API returned {reason}")]
    UnexpectedResponse {
        /// What was unexpected.
        reason: String,
    },

    /// None of the requested days has prices, for example because tomorrow's prices aren't
    /// published yet. A period where only some days have prices returns those prices.
    #[error("no energy prices found for this period")]
    NoPrices,

    /// No price covers the instant, for example because the current slot's price isn't
    /// published yet.
    #[error("no price applies at {at}")]
    PriceNotFound {
        /// The instant that no price covers.
        at: Timestamp,
    },

    /// The API offers no prices at this interval for this energy type: electricity has
    /// quarter-hour and hourly prices, gas only daily prices.
    #[error(
        "{energy_type} prices aren't available per {interval}; electricity has quarter-hour \
         and hourly prices, gas only daily prices"
    )]
    UnsupportedInterval {
        /// The requested interval.
        interval: Interval,
        /// The requested energy type.
        energy_type: EnergyType,
    },

    /// A query's start date comes after its end date.
    #[error("the start date {start} is after the end date {end}")]
    InvalidDateRange {
        /// The query's start date.
        start: Date,
        /// The query's end date.
        end: Date,
    },

    /// A URL is invalid: a base URL that isn't an absolute `http` or `https` URL without a
    /// query or fragment, or a request path that leads outside the base URL.
    #[error("invalid URL `{url}`: {reason}")]
    InvalidUrl {
        /// The URL or path as given, with any user name and password replaced by `***`, or
        /// `<invalid URL>` for text with an `@` whose credentials can't be told apart.
        url: String,
        /// Why it's invalid. A base URL in it has its credentials redacted too.
        reason: String,
    },

    /// The `User-Agent` isn't a valid header value: it contains a character other than visible
    /// ASCII, a space or a tab, such as a line break or an accented letter.
    #[error(
        "invalid User-Agent {user_agent:?}: a header value can only contain visible ASCII \
         characters, spaces and tabs"
    )]
    InvalidUserAgent {
        /// The `User-Agent` as given.
        user_agent: String,
    },

    /// The client's timeout is zero, which would fail every request.
    #[error("the timeout must be longer than zero")]
    ZeroTimeout,

    /// A date or time zone calculation failed, such as looking up a time zone that the time
    /// zone database doesn't contain.
    #[error("a date or time zone calculation failed")]
    Time(#[from] jiff::Error),
}

impl Error {
    pub(crate) const fn unsupported(interval: Interval, energy_type: EnergyType) -> Self {
        Self::UnsupportedInterval {
            interval,
            energy_type,
        }
    }

    /// Whether the API couldn't be reached, failed, or answered in an unexpected way: the
    /// PHP package's `ApiException` ([`Http`](Self::Http), [`Status`](Self::Status),
    /// [`Decode`](Self::Decode) and [`UnexpectedResponse`](Self::UnexpectedResponse)).
    #[must_use]
    pub const fn is_api(&self) -> bool {
        matches!(
            self,
            Self::Http(_)
                | Self::Status { .. }
                | Self::Decode { .. }
                | Self::UnexpectedResponse { .. }
        )
    }

    /// Whether there are no prices (yet) for what was asked: the PHP package's
    /// `NoPricesException` ([`NotPublished`](Self::NotPublished), [`NoPrices`](Self::NoPrices)
    /// and [`PriceNotFound`](Self::PriceNotFound)).
    #[must_use]
    pub const fn is_no_prices(&self) -> bool {
        matches!(
            self,
            Self::NotPublished { .. } | Self::NoPrices | Self::PriceNotFound { .. }
        )
    }

    /// Whether the input was invalid, so no request was sent: the PHP package's
    /// `InvalidArgumentException` ([`UnsupportedInterval`](Self::UnsupportedInterval),
    /// [`InvalidDateRange`](Self::InvalidDateRange), [`InvalidUrl`](Self::InvalidUrl),
    /// [`InvalidUserAgent`](Self::InvalidUserAgent) and [`ZeroTimeout`](Self::ZeroTimeout)).
    #[must_use]
    pub const fn is_invalid_input(&self) -> bool {
        matches!(
            self,
            Self::UnsupportedInterval { .. }
                | Self::InvalidDateRange { .. }
                | Self::InvalidUrl { .. }
                | Self::InvalidUserAgent { .. }
                | Self::ZeroTimeout
        )
    }

    /// The HTTP status of an unsuccessful response (the PHP exceptions' `getCode()`), if the
    /// API sent one.
    #[must_use]
    pub fn status(&self) -> Option<StatusCode> {
        match self {
            Self::Status { status, .. } => Some(*status),
            Self::NotPublished { .. } => Some(StatusCode::NOT_FOUND),
            Self::Http(error) => error.status(),
            _ => None,
        }
    }
}

/// Formats the API's explanation as a suffix: `": message"`, or nothing.
fn reason(message: Option<&str>) -> String {
    message.map_or_else(String::new, |message| format!(": {message}"))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn status_errors_include_the_api_message() {
        let error = Error::Status {
            status: StatusCode::BAD_REQUEST,
            message: Some("invalid interval type for electricity: daily".to_owned()),
            body: String::new(),
        };
        assert_eq!(
            error.to_string(),
            "the EnergyZero API returned HTTP 400: invalid interval type for electricity: daily"
        );
        assert_eq!(error.status(), Some(StatusCode::BAD_REQUEST));

        let error = Error::Status {
            status: StatusCode::SERVICE_UNAVAILABLE,
            message: None,
            body: String::new(),
        };
        assert_eq!(error.to_string(), "the EnergyZero API returned HTTP 503");
    }

    #[test]
    fn not_published_errors_include_the_api_message() {
        let error = Error::NotPublished {
            message: Some("prices do not span the whole requested date".to_owned()),
        };

        assert_eq!(
            error.to_string(),
            "the EnergyZero API has no prices: prices do not span the whole requested date"
        );
        assert_eq!(error.status(), Some(StatusCode::NOT_FOUND));
    }

    #[test]
    fn errors_fall_into_the_php_packages_groups() {
        let api = [
            Error::Status {
                status: StatusCode::INTERNAL_SERVER_ERROR,
                message: None,
                body: String::new(),
            },
            Error::Decode {
                source: serde_json::from_str::<u8>("x").unwrap_err(),
                body: "x".to_owned(),
            },
            Error::UnexpectedResponse {
                reason: "no `base` prices".to_owned(),
            },
        ];
        let no_prices = [
            Error::NotPublished { message: None },
            Error::NoPrices,
            Error::PriceNotFound {
                at: Timestamp::UNIX_EPOCH,
            },
        ];
        let invalid_input = [
            Error::unsupported(Interval::Day, EnergyType::Electricity),
            Error::InvalidDateRange {
                start: Date::MAX,
                end: Date::MIN,
            },
            Error::InvalidUrl {
                url: "x".to_owned(),
                reason: "y".to_owned(),
            },
            Error::InvalidUserAgent {
                user_agent: "z".to_owned(),
            },
            Error::ZeroTimeout,
        ];

        for error in &api {
            assert!(error.is_api() && !error.is_no_prices() && !error.is_invalid_input());
        }
        for error in &no_prices {
            assert!(error.is_no_prices() && !error.is_api() && !error.is_invalid_input());
        }
        for error in &invalid_input {
            assert!(error.is_invalid_input() && !error.is_api() && !error.is_no_prices());
        }
    }
}
