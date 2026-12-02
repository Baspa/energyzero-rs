//! Typed request options for the `energyprices` endpoint.

use jiff::Timestamp;
use jiff::civil::Date;
use jiff::tz::TimeZone;

use crate::error::{Error, Result};
use crate::types::{EnergyType, Interval};

/// Which prices to fetch: a period of whole days, plus optional overrides of the client's
/// defaults.
///
/// The days are calendar days in the client's time zone (`Europe/Amsterdam` unless configured
/// otherwise), from midnight on the start date up to and including the last millisecond of the
/// end date. The client converts them to the UTC instants the API expects, so daylight saving
/// time is accounted for.
///
/// The interval, energy type and VAT setting fall back to the client's defaults (hourly
/// electricity prices including VAT, unless the client was built with other defaults) when the
/// query doesn't set them.
///
/// ```
/// use energyzero::jiff::civil::date;
/// use energyzero::{EnergyType, Interval, PriceQuery};
///
/// // Today's prices, with the client's defaults.
/// let today = PriceQuery::today();
///
/// // Quarter-hour prices for two days, without VAT.
/// let range = PriceQuery::new(date(2024, 1, 15), date(2024, 1, 16))
///     .interval(Interval::Quarter)
///     .vat(false);
///
/// // Gas prices for a single day.
/// let gas = PriceQuery::day(date(2024, 1, 15)).energy_type(EnergyType::Gas);
/// ```
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
#[must_use]
pub struct PriceQuery {
    period: Period,
    interval: Option<Interval>,
    energy_type: Option<EnergyType>,
    vat: Option<bool>,
}

/// The days a query covers. `Today` and `Tomorrow` resolve when the request is sent, in the
/// client's time zone.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
enum Period {
    Today,
    Tomorrow,
    Dates { start: Date, end: Date },
}

impl PriceQuery {
    const fn with_period(period: Period) -> Self {
        Self {
            period,
            interval: None,
            energy_type: None,
            vat: None,
        }
    }

    /// The prices from the start of `start` through the end of `end`, both inclusive.
    ///
    /// Sending a query whose `start` comes after its `end` fails with
    /// [`Error::InvalidDateRange`].
    pub const fn new(start: Date, end: Date) -> Self {
        Self::with_period(Period::Dates { start, end })
    }

    /// The prices for a single day.
    pub const fn day(date: Date) -> Self {
        Self::new(date, date)
    }

    /// The prices for the current day in the client's time zone, determined when the request is
    /// sent.
    pub const fn today() -> Self {
        Self::with_period(Period::Today)
    }

    /// The prices for the next day in the client's time zone, determined when the request is
    /// sent.
    ///
    /// The API publishes the next day's electricity prices around 14:00 UTC; before that, the
    /// request fails with [`Error::NoPrices`]. Gas is priced per gas day, from 06:00 to 06:00:
    /// until the new gas day's price is published early that morning, a gas query for tomorrow
    /// returns only the hours before 06:00, at today's gas price.
    pub const fn tomorrow() -> Self {
        Self::with_period(Period::Tomorrow)
    }

    /// Fetch prices at this interval instead of the client's default.
    ///
    /// Gas prices aren't available per [`Interval::Quarter`]: fetching them fails with
    /// [`Error::UnsupportedInterval`].
    pub const fn interval(mut self, interval: Interval) -> Self {
        self.interval = Some(interval);
        self
    }

    /// Fetch prices for this energy type instead of the client's default.
    pub const fn energy_type(mut self, energy_type: EnergyType) -> Self {
        self.energy_type = Some(energy_type);
        self
    }

    /// Include VAT in the prices (`true`) or leave it out (`false`), instead of following the
    /// client's default.
    pub const fn vat(mut self, include: bool) -> Self {
        self.vat = Some(include);
        self
    }

    /// Resolves the query into the API's parameters, relative to `now` in `time_zone`.
    pub(crate) fn resolve(
        self,
        now: Timestamp,
        time_zone: &TimeZone,
        defaults: Defaults,
    ) -> Result<ResolvedQuery> {
        let (start, end) = match self.period {
            Period::Today => {
                let today = time_zone.to_datetime(now).date();
                (today, today)
            }
            Period::Tomorrow => {
                let tomorrow = time_zone.to_datetime(now).date().tomorrow()?;
                (tomorrow, tomorrow)
            }
            Period::Dates { start, end } => (start, end),
        };

        if start > end {
            return Err(Error::InvalidDateRange { start, end });
        }

        let interval = self.interval.unwrap_or(defaults.interval);
        let energy_type = self.energy_type.unwrap_or(defaults.energy_type);

        // The API answers with an empty series, which would look like unpublished prices.
        if interval == Interval::Quarter && energy_type == EnergyType::Gas {
            return Err(Error::UnsupportedInterval {
                interval,
                energy_type,
            });
        }

        Ok(ResolvedQuery {
            from: time_zone.to_timestamp(start.at(0, 0, 0, 0))?,
            till: time_zone.to_timestamp(end.at(23, 59, 59, 999_000_000))?,
            interval,
            energy_type,
            vat: self.vat.unwrap_or(defaults.vat),
        })
    }
}

/// The client's defaults, which a query falls back to.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct Defaults {
    pub(crate) interval: Interval,
    pub(crate) energy_type: EnergyType,
    pub(crate) vat: bool,
}

impl Default for Defaults {
    fn default() -> Self {
        Self {
            interval: Interval::Hour,
            energy_type: EnergyType::Electricity,
            vat: true,
        }
    }
}

/// A query with its period converted to UTC instants and its defaults filled in.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct ResolvedQuery {
    pub(crate) from: Timestamp,
    pub(crate) till: Timestamp,
    pub(crate) interval: Interval,
    pub(crate) energy_type: EnergyType,
    pub(crate) vat: bool,
}

impl ResolvedQuery {
    /// The query string parameters of the `energyprices` endpoint.
    pub(crate) fn params(&self) -> [(&'static str, String); 5] {
        [
            ("fromDate", format_instant(self.from)),
            ("tillDate", format_instant(self.till)),
            ("interval", self.interval.code().to_string()),
            ("usageType", self.energy_type.code().to_string()),
            ("inclBtw", self.vat.to_string()),
        ]
    }
}

/// Formats an instant the way the API expects: UTC with milliseconds, as in
/// `2024-01-14T23:00:00.000Z`.
fn format_instant(instant: Timestamp) -> String {
    instant.strftime("%Y-%m-%dT%H:%M:%S%.3fZ").to_string()
}

#[cfg(test)]
mod tests {
    use jiff::civil::date;

    use super::*;

    fn amsterdam() -> TimeZone {
        TimeZone::get("Europe/Amsterdam").unwrap()
    }

    fn now() -> Timestamp {
        "2024-01-15T12:00:00Z".parse().unwrap()
    }

    fn params(query: PriceQuery, now: Timestamp) -> Vec<(&'static str, String)> {
        query
            .resolve(now, &amsterdam(), Defaults::default())
            .unwrap()
            .params()
            .to_vec()
    }

    fn param(query: PriceQuery, name: &str) -> String {
        params(query, now())
            .into_iter()
            .find(|(key, _)| *key == name)
            .map(|(_, value)| value)
            .unwrap()
    }

    #[test]
    fn a_winter_day_starts_at_23_00_utc() {
        assert_eq!(
            params(PriceQuery::day(date(2024, 1, 15)), now()),
            [
                ("fromDate", "2024-01-14T23:00:00.000Z".to_owned()),
                ("tillDate", "2024-01-15T22:59:59.999Z".to_owned()),
                ("interval", "4".to_owned()),
                ("usageType", "1".to_owned()),
                ("inclBtw", "true".to_owned()),
            ]
        );
    }

    #[test]
    fn a_summer_day_starts_at_22_00_utc() {
        let query = PriceQuery::day(date(2024, 7, 15));

        assert_eq!(param(query, "fromDate"), "2024-07-14T22:00:00.000Z");
        assert_eq!(param(query, "tillDate"), "2024-07-15T21:59:59.999Z");
    }

    #[test]
    fn daylight_saving_transitions_are_respected() {
        // 31 March 2024 lasts 23 hours in Amsterdam, 27 October 2024 lasts 25 hours.
        let spring = PriceQuery::day(date(2024, 3, 31));
        assert_eq!(param(spring, "fromDate"), "2024-03-30T23:00:00.000Z");
        assert_eq!(param(spring, "tillDate"), "2024-03-31T21:59:59.999Z");

        let autumn = PriceQuery::day(date(2024, 10, 27));
        assert_eq!(param(autumn, "fromDate"), "2024-10-26T22:00:00.000Z");
        assert_eq!(param(autumn, "tillDate"), "2024-10-27T22:59:59.999Z");
    }

    #[test]
    fn a_range_spans_from_the_first_to_the_last_day() {
        let query = PriceQuery::new(date(2024, 1, 1), date(2024, 1, 2));

        assert_eq!(param(query, "fromDate"), "2023-12-31T23:00:00.000Z");
        assert_eq!(param(query, "tillDate"), "2024-01-02T22:59:59.999Z");
    }

    #[test]
    fn the_time_zone_is_configurable() {
        let resolved = PriceQuery::day(date(2024, 1, 15))
            .resolve(now(), &TimeZone::UTC, Defaults::default())
            .unwrap();

        assert_eq!(resolved.from, "2024-01-15T00:00:00Z".parse().unwrap());
        assert_eq!(resolved.till, "2024-01-15T23:59:59.999Z".parse().unwrap());
    }

    #[test]
    fn today_and_tomorrow_follow_the_local_date() {
        // 23:30 UTC on 14 January is already 15 January in Amsterdam.
        let late_evening: Timestamp = "2024-01-14T23:30:00Z".parse().unwrap();

        let today = params(PriceQuery::today(), late_evening);
        assert_eq!(today[0].1, "2024-01-14T23:00:00.000Z");

        let tomorrow = params(PriceQuery::tomorrow(), late_evening);
        assert_eq!(tomorrow[0].1, "2024-01-15T23:00:00.000Z");
        assert_eq!(tomorrow[1].1, "2024-01-16T22:59:59.999Z");
    }

    #[test]
    fn overrides_replace_the_defaults() {
        let query = PriceQuery::day(date(2024, 1, 15))
            .interval(Interval::Week)
            .energy_type(EnergyType::Gas)
            .vat(false);

        assert_eq!(param(query, "interval"), "6");
        assert_eq!(param(query, "usageType"), "3");
        assert_eq!(param(query, "inclBtw"), "false");
    }

    #[test]
    fn the_defaults_fill_in_unset_options() {
        let defaults = Defaults {
            interval: Interval::Day,
            energy_type: EnergyType::Gas,
            vat: false,
        };

        let resolved = PriceQuery::day(date(2024, 1, 15))
            .resolve(now(), &amsterdam(), defaults)
            .unwrap();

        assert_eq!(resolved.interval, Interval::Day);
        assert_eq!(resolved.energy_type, EnergyType::Gas);
        assert!(!resolved.vat);

        let resolved = PriceQuery::day(date(2024, 1, 15))
            .vat(true)
            .resolve(now(), &amsterdam(), defaults)
            .unwrap();
        assert!(resolved.vat);
    }

    #[test]
    fn quarter_hour_gas_prices_are_rejected() {
        let error = PriceQuery::today()
            .interval(Interval::Quarter)
            .energy_type(EnergyType::Gas)
            .resolve(now(), &amsterdam(), Defaults::default())
            .unwrap_err();

        assert!(matches!(
            error,
            Error::UnsupportedInterval {
                interval: Interval::Quarter,
                energy_type: EnergyType::Gas,
            }
        ));
        assert_eq!(error.to_string(), "gas prices aren't available per quarter");

        // Also when the client's defaults make up the combination.
        let defaults = Defaults {
            interval: Interval::Quarter,
            energy_type: EnergyType::Gas,
            vat: true,
        };
        let query = PriceQuery::today();
        assert!(matches!(
            query.resolve(now(), &amsterdam(), defaults),
            Err(Error::UnsupportedInterval { .. })
        ));

        // Each half on its own is fine.
        assert!(
            query
                .energy_type(EnergyType::Electricity)
                .resolve(now(), &amsterdam(), defaults)
                .is_ok()
        );
        assert!(
            query
                .interval(Interval::Hour)
                .resolve(now(), &amsterdam(), defaults)
                .is_ok()
        );
    }

    #[test]
    fn a_reversed_range_is_rejected() {
        let error = PriceQuery::new(date(2024, 1, 2), date(2024, 1, 1))
            .resolve(now(), &amsterdam(), Defaults::default())
            .unwrap_err();

        assert!(matches!(error, Error::InvalidDateRange { .. }));
        assert_eq!(
            error.to_string(),
            "the start date 2024-01-02 is after the end date 2024-01-01"
        );
    }
}
