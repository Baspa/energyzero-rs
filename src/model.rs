//! Typed models of the API's responses, with helpers to analyse a series of prices.

use jiff::tz::TimeZone;
use jiff::{Timestamp, ZonedDateTime};
use serde::{Deserialize, Serialize};

use crate::types::Interval;

/// One price in a series: the price that applies from [`reading_date`](Self::reading_date)
/// for one quarter-hour, hour or longer period, depending on the series' interval (see
/// [`EnergyPrices::price_at`]).
///
/// Prices are in euro per kWh for electricity and euro per m³ for gas, including VAT unless the
/// request excluded it.
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
#[non_exhaustive]
pub struct Price {
    /// When the price starts to apply, as an exact instant (the API's `readingDate`).
    #[serde(rename = "readingDate", with = "timestamp")]
    pub reading_date: Timestamp,
    /// The price, in euro per unit of energy (the API's `price`).
    pub price: f64,
}

impl Price {
    /// Creates a price that applies from `reading_date`.
    #[must_use]
    pub const fn new(reading_date: Timestamp, price: f64) -> Self {
        Self {
            reading_date,
            price,
        }
    }

    /// The moment the price starts to apply, in the given time zone.
    ///
    /// ```
    /// use energyzero::Price;
    /// use energyzero::jiff::Timestamp;
    /// use energyzero::jiff::tz::TimeZone;
    ///
    /// let price = Price::new("2024-01-15T13:00:00Z".parse::<Timestamp>()?, 0.08);
    /// let amsterdam = TimeZone::get("Europe/Amsterdam")?;
    ///
    /// assert_eq!(price.reading_date_in(&amsterdam).hour(), 14);
    /// # Ok::<(), Box<dyn std::error::Error>>(())
    /// ```
    #[must_use]
    pub fn reading_date_in(&self, time_zone: &TimeZone) -> ZonedDateTime {
        self.reading_date.to_zoned_datetime(time_zone.clone())
    }
}

/// A series of prices, as the `energyprices` endpoint returns it.
///
/// Besides the raw data, `EnergyPrices` offers the helpers the original PHP client exposed as
/// separate requests, so a single response can answer several questions:
///
/// ```
/// use energyzero::EnergyPrices;
///
/// let prices: EnergyPrices = serde_json::from_str(r#"{
///     "Prices": [
///         { "readingDate": "2024-01-15T23:00:00Z", "price": 0.25 },
///         { "readingDate": "2024-01-16T00:00:00Z", "price": 0.21 },
///         { "readingDate": "2024-01-16T01:00:00Z", "price": 0.32 }
///     ],
///     "average": 0.26,
///     "fromDate": "2024-01-15T23:00:00Z",
///     "tillDate": "2024-01-16T01:59:59.999Z",
///     "intervalType": 4
/// }"#)?;
///
/// assert_eq!(prices.lowest().map(|price| price.price), Some(0.21));
/// assert_eq!(prices.highest().map(|price| price.price), Some(0.32));
/// assert_eq!(prices.below(0.30).len(), 2);
/// assert_eq!(prices.valley(1)[0].price, 0.21);
/// # Ok::<(), serde_json::Error>(())
/// ```
///
/// Serializing an `EnergyPrices` produces the API's own JSON format, so a response can be cached
/// and read back.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[non_exhaustive]
pub struct EnergyPrices {
    /// The prices, in the order the API returned them (chronological).
    #[serde(rename = "Prices")]
    pub prices: Vec<Price>,
    /// The average price of the period, as the API reported it.
    ///
    /// The API rounds it, and reports `0` for a period without prices. Use
    /// [`mean`](Self::mean) to compute the exact mean of [`prices`](Self::prices).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub average: Option<f64>,
    /// The start of the requested period (the API's `fromDate`).
    #[serde(
        rename = "fromDate",
        default,
        with = "timestamp::option",
        skip_serializing_if = "Option::is_none"
    )]
    pub from: Option<Timestamp>,
    /// The end of the requested period, inclusive (the API's `tillDate`).
    #[serde(
        rename = "tillDate",
        default,
        with = "timestamp::option",
        skip_serializing_if = "Option::is_none"
    )]
    pub till: Option<Timestamp>,
    /// The interval of the prices (the API's `intervalType`), or `None` when the API leaves it
    /// out or sends a value that isn't a known interval code.
    #[serde(
        rename = "intervalType",
        default,
        deserialize_with = "lenient_interval",
        skip_serializing_if = "Option::is_none"
    )]
    pub interval: Option<Interval>,
}

impl EnergyPrices {
    /// Creates a series from prices alone, without the period's metadata.
    #[must_use]
    pub const fn new(prices: Vec<Price>) -> Self {
        Self {
            prices,
            average: None,
            from: None,
            till: None,
            interval: None,
        }
    }

    /// The number of prices in the series.
    #[must_use]
    pub fn len(&self) -> usize {
        self.prices.len()
    }

    /// Whether the series holds no prices.
    #[must_use]
    pub fn is_empty(&self) -> bool {
        self.prices.is_empty()
    }

    /// Iterates over the prices in order.
    pub fn iter(&self) -> std::slice::Iter<'_, Price> {
        self.prices.iter()
    }

    /// The lowest price. When several prices tie, the earliest one in the series wins.
    #[doc(alias = "getLowestPriceForPeriod")]
    #[must_use]
    pub fn lowest(&self) -> Option<Price> {
        self.iter()
            .copied()
            .min_by(|a, b| a.price.total_cmp(&b.price))
    }

    /// The highest price. When several prices tie, the earliest one in the series wins.
    #[doc(alias = "getHighestPriceForPeriod")]
    #[must_use]
    pub fn highest(&self) -> Option<Price> {
        // `min_by` with a reversed ordering keeps the first of equal maximums.
        self.iter()
            .copied()
            .min_by(|a, b| b.price.total_cmp(&a.price))
    }

    /// The arithmetic mean of the prices, computed locally, or `None` without prices.
    ///
    /// Unlike [`average`](Self::average), this isn't rounded.
    #[must_use]
    pub fn mean(&self) -> Option<f64> {
        if self.prices.is_empty() {
            return None;
        }

        let sum: f64 = self.iter().map(|price| price.price).sum();

        Some(sum / self.prices.len() as f64)
    }

    /// The prices strictly above `threshold`, in order.
    #[doc(alias = "getPricesAboveThreshold")]
    #[must_use]
    pub fn above(&self, threshold: f64) -> Vec<Price> {
        self.iter()
            .filter(|price| price.price > threshold)
            .copied()
            .collect()
    }

    /// The prices strictly below `threshold`, in order.
    #[doc(alias = "getPricesBelowThreshold")]
    #[must_use]
    pub fn below(&self, threshold: f64) -> Vec<Price> {
        self.iter()
            .filter(|price| price.price < threshold)
            .copied()
            .collect()
    }

    /// The `count` most expensive prices, most expensive first.
    ///
    /// Equal prices keep their order in the series.
    #[doc(alias = "getPeakHours")]
    #[must_use]
    pub fn peak(&self, count: usize) -> Vec<Price> {
        let mut prices = self.prices.clone();
        prices.sort_by(|a, b| b.price.total_cmp(&a.price));
        prices.truncate(count);
        prices
    }

    /// The `count` cheapest prices, cheapest first.
    ///
    /// Equal prices keep their order in the series. `valley(1)` is the cheapest moment.
    #[doc(alias = "getValleyHours")]
    #[doc(alias = "cheapest")]
    #[must_use]
    pub fn valley(&self, count: usize) -> Vec<Price> {
        let mut prices = self.prices.clone();
        prices.sort_by(|a, b| a.price.total_cmp(&b.price));
        prices.truncate(count);
        prices
    }

    /// The prices whose start falls on one of `hours` (0 to 23) in `time_zone`, in order.
    ///
    /// ```
    /// use energyzero::{EnergyPrices, Price};
    /// use energyzero::jiff::tz::TimeZone;
    ///
    /// let prices = EnergyPrices::new(vec![
    ///     Price::new("2024-07-15T06:00:00Z".parse()?, 0.10),
    ///     Price::new("2024-07-15T07:00:00Z".parse()?, 0.12),
    /// ]);
    /// let amsterdam = TimeZone::get("Europe/Amsterdam")?;
    ///
    /// // 06:00 UTC is 08:00 in Amsterdam during summer time.
    /// assert_eq!(prices.at_hours(&[8], &amsterdam)[0].price, 0.10);
    /// # Ok::<(), Box<dyn std::error::Error>>(())
    /// ```
    #[doc(alias = "getPricesForHours")]
    #[must_use]
    pub fn at_hours(&self, hours: &[i8], time_zone: &TimeZone) -> Vec<Price> {
        self.iter()
            .filter(|price| hours.contains(&time_zone.to_datetime(price.reading_date).hour()))
            .copied()
            .collect()
    }

    /// The price that applies at `instant`, or `None` when no price in the series covers it.
    ///
    /// A price applies from its [`reading_date`](Price::reading_date). In quarter-hour and
    /// hourly series, it covers exactly that slot (15 minutes or one hour), so an instant in a
    /// gap between slots or after the last slot has no price. That's the case for tomorrow's
    /// hours before the API publishes them, even when the requested period includes tomorrow.
    /// For other intervals, or when the interval is unknown, a price lasts until the next one
    /// starts. An instant after [`till`](Self::till) never has a price.
    #[must_use]
    pub fn price_at(&self, instant: Timestamp) -> Option<Price> {
        if self.till.is_some_and(|till| instant > till) {
            return None;
        }

        let price = self
            .iter()
            .filter(|price| price.reading_date <= instant)
            .max_by_key(|price| price.reading_date)
            .copied()?;

        if let Some(length) = self.interval.and_then(Interval::fixed_duration) {
            return match price.reading_date.checked_add(length) {
                Ok(end) if instant >= end => None,
                _ => Some(price),
            };
        }

        // Any later price starts after `instant`, so this price is the latest one that started.
        Some(price)
    }

    /// The price that applies right now, as [`price_at`](Self::price_at) finds it.
    #[doc(alias = "getCurrentPrice")]
    #[must_use]
    pub fn current(&self) -> Option<Price> {
        self.price_at(Timestamp::now())
    }
}

impl<'a> IntoIterator for &'a EnergyPrices {
    type Item = &'a Price;
    type IntoIter = std::slice::Iter<'a, Price>;

    fn into_iter(self) -> Self::IntoIter {
        self.iter()
    }
}

impl IntoIterator for EnergyPrices {
    type Item = Price;
    type IntoIter = std::vec::IntoIter<Price>;

    fn into_iter(self) -> Self::IntoIter {
        self.prices.into_iter()
    }
}

/// Reads `intervalType` leniently: an unknown code or a value that isn't an integer becomes
/// `None` instead of failing the whole response, since the prices are still usable.
///
/// It goes through [`serde_json::Value`] because `serde_json`'s `arbitrary_precision` feature,
/// which another crate in the build may enable, hands numbers to a self-describing visitor as a
/// map rather than as an integer.
fn lenient_interval<'de, D>(deserializer: D) -> Result<Option<Interval>, D::Error>
where
    D: serde::Deserializer<'de>,
{
    let value = serde_json::Value::deserialize(deserializer)?;

    Ok(value
        .as_u64()
        .and_then(|code| u8::try_from(code).ok())
        .and_then(Interval::from_code))
}

/// Serde helpers for the API's timestamps.
///
/// The API sends RFC 3339 timestamps in UTC (`2024-01-15T23:00:00Z`). Timestamps without an
/// offset are read as UTC too, so hand-written fixtures without the `Z` still parse.
mod timestamp {
    use jiff::Timestamp;
    use jiff::civil::DateTime;
    use jiff::tz::TimeZone;
    use serde::{Deserialize, Deserializer, Serializer, de};

    pub(super) fn parse(text: &str) -> Result<Timestamp, jiff::Error> {
        text.parse::<Timestamp>().or_else(|error| {
            text.parse::<DateTime>()
                .and_then(|datetime| TimeZone::UTC.to_timestamp(datetime))
                .map_err(|_| error)
        })
    }

    pub(super) fn serialize<S: Serializer>(
        timestamp: &Timestamp,
        serializer: S,
    ) -> Result<S::Ok, S::Error> {
        serializer.collect_str(timestamp)
    }

    pub(super) fn deserialize<'de, D: Deserializer<'de>>(
        deserializer: D,
    ) -> Result<Timestamp, D::Error> {
        let text = String::deserialize(deserializer)?;

        parse(&text).map_err(de::Error::custom)
    }

    pub(super) mod option {
        use jiff::Timestamp;
        use serde::{Deserialize, Deserializer, Serializer, de};

        pub(in super::super) fn serialize<S: Serializer>(
            timestamp: &Option<Timestamp>,
            serializer: S,
        ) -> Result<S::Ok, S::Error> {
            match timestamp {
                Some(timestamp) => serializer.serialize_some(&timestamp.to_string()),
                None => serializer.serialize_none(),
            }
        }

        pub(in super::super) fn deserialize<'de, D: Deserializer<'de>>(
            deserializer: D,
        ) -> Result<Option<Timestamp>, D::Error> {
            Option::<String>::deserialize(deserializer)?
                .map(|text| super::parse(&text).map_err(de::Error::custom))
                .transpose()
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn ts(text: &str) -> Timestamp {
        text.parse().unwrap()
    }

    fn series(prices: &[(&str, f64)]) -> EnergyPrices {
        EnergyPrices::new(
            prices
                .iter()
                .map(|(date, price)| Price::new(ts(date), *price))
                .collect(),
        )
    }

    fn amounts(prices: &[Price]) -> Vec<f64> {
        prices.iter().map(|price| price.price).collect()
    }

    fn amsterdam() -> TimeZone {
        TimeZone::get("Europe/Amsterdam").unwrap()
    }

    #[test]
    fn deserializes_an_api_response() {
        let prices: EnergyPrices = serde_json::from_str(
            r#"{
                "Prices": [
                    {"readingDate": "2026-11-29T23:00:00Z", "price": 0.24},
                    {"readingDate": "2026-11-30T00:00:00Z", "price": 0.23}
                ],
                "intervalType": 4,
                "fromDate": "2026-11-29T23:00:00Z",
                "tillDate": "2026-11-30T22:59:59.999Z",
                "average": 0.26
            }"#,
        )
        .unwrap();

        assert_eq!(prices.len(), 2);
        assert_eq!(prices.prices[0].reading_date, ts("2026-11-29T23:00:00Z"));
        assert_eq!(prices.prices[1].price, 0.23);
        assert_eq!(prices.average, Some(0.26));
        assert_eq!(prices.from, Some(ts("2026-11-29T23:00:00Z")));
        assert_eq!(prices.till, Some(ts("2026-11-30T22:59:59.999Z")));
        assert_eq!(prices.interval, Some(Interval::Hour));
    }

    #[test]
    fn metadata_is_optional() {
        let prices: EnergyPrices = serde_json::from_str(
            r#"{"Prices": [{"readingDate": "2023-05-01T00:00:00Z", "price": 0.1}]}"#,
        )
        .unwrap();

        assert_eq!(prices.average, None);
        assert_eq!(prices.from, None);
        assert_eq!(prices.till, None);
        assert_eq!(prices.interval, None);
    }

    #[test]
    fn an_unusable_interval_type_does_not_fail_the_response() {
        for interval_type in [
            "42", "300", "-4", "4.5", "\"4\"", "\"hour\"", "true", "null", "{}",
        ] {
            let prices: EnergyPrices = serde_json::from_str(&format!(
                r#"{{
                    "Prices": [{{"readingDate": "2026-11-29T23:00:00Z", "price": 0.24}}],
                    "intervalType": {interval_type}
                }}"#
            ))
            .unwrap_or_else(|error| panic!("{interval_type}: {error}"));

            assert_eq!(prices.interval, None, "{interval_type}");
            assert_eq!(prices.len(), 1, "{interval_type}");
        }
    }

    #[test]
    fn a_known_interval_type_decodes() {
        let prices: EnergyPrices =
            serde_json::from_str(r#"{"Prices": [], "intervalType": 3}"#).unwrap();
        assert_eq!(prices.interval, Some(Interval::Quarter));

        let prices: EnergyPrices = serde_json::from_str(r#"{"Prices": []}"#).unwrap();
        assert_eq!(prices.interval, None);
    }

    #[test]
    fn whole_number_prices_decode() {
        // The live API sends round prices as integers, such as `"price": 1`.
        let price: Price =
            serde_json::from_str(r#"{"readingDate": "2026-11-30T23:00:00Z", "price": 1}"#).unwrap();

        assert_eq!(price.price, 1.0);
    }

    #[test]
    fn timestamps_without_an_offset_are_utc() {
        let price: Price =
            serde_json::from_str(r#"{"readingDate": "2023-05-01T08:00:00", "price": 0.1}"#)
                .unwrap();

        assert_eq!(price.reading_date, ts("2023-05-01T08:00:00Z"));
    }

    #[test]
    fn timestamps_with_an_offset_are_converted() {
        let price: Price =
            serde_json::from_str(r#"{"readingDate": "2023-05-01T08:00:00+02:00", "price": 0.1}"#)
                .unwrap();

        assert_eq!(price.reading_date, ts("2023-05-01T06:00:00Z"));
    }

    #[test]
    fn invalid_timestamps_are_rejected() {
        let error = serde_json::from_str::<Price>(r#"{"readingDate": "yesterday", "price": 0.1}"#)
            .unwrap_err();

        assert!(error.is_data(), "{error}");
    }

    #[test]
    fn serializes_to_the_api_format_and_back() {
        let mut prices = series(&[("2026-11-29T23:00:00Z", 0.24)]);
        prices.average = Some(0.24);
        prices.from = Some(ts("2026-11-29T23:00:00Z"));
        prices.till = Some(ts("2026-11-30T22:59:59.999Z"));
        prices.interval = Some(Interval::Hour);

        let json = serde_json::to_value(&prices).unwrap();
        assert_eq!(
            json,
            serde_json::json!({
                "Prices": [{"readingDate": "2026-11-29T23:00:00Z", "price": 0.24}],
                "average": 0.24,
                "fromDate": "2026-11-29T23:00:00Z",
                "tillDate": "2026-11-30T22:59:59.999Z",
                "intervalType": 4
            })
        );

        let back: EnergyPrices = serde_json::from_value(json).unwrap();
        assert_eq!(back, prices);
    }

    #[test]
    fn missing_metadata_is_left_out_when_serializing() {
        let json = serde_json::to_value(series(&[("2023-05-01T00:00:00Z", 0.1)])).unwrap();

        assert_eq!(
            json,
            serde_json::json!({"Prices": [{"readingDate": "2023-05-01T00:00:00Z", "price": 0.1}]})
        );
    }

    #[test]
    fn lowest_and_highest() {
        let prices = series(&[("2023-05-01T00:00:00Z", 0.1), ("2023-05-01T01:00:00Z", 0.2)]);

        assert_eq!(
            prices.lowest(),
            Some(Price::new(ts("2023-05-01T00:00:00Z"), 0.1))
        );
        assert_eq!(
            prices.highest(),
            Some(Price::new(ts("2023-05-01T01:00:00Z"), 0.2))
        );
    }

    #[test]
    fn ties_resolve_to_the_earliest_price() {
        let prices = series(&[
            ("2023-05-01T00:00:00Z", 0.3),
            ("2023-05-01T01:00:00Z", 0.1),
            ("2023-05-01T02:00:00Z", 0.3),
            ("2023-05-01T03:00:00Z", 0.1),
        ]);

        assert_eq!(
            prices.lowest().unwrap().reading_date,
            ts("2023-05-01T01:00:00Z")
        );
        assert_eq!(
            prices.highest().unwrap().reading_date,
            ts("2023-05-01T00:00:00Z")
        );
    }

    #[test]
    fn negative_prices_count_as_lowest() {
        let prices = series(&[
            ("2023-05-01T11:00:00Z", 0.02),
            ("2023-05-01T12:00:00Z", -0.05),
        ]);

        assert_eq!(prices.lowest().unwrap().price, -0.05);
    }

    #[test]
    fn empty_series_have_no_statistics() {
        let prices = EnergyPrices::new(Vec::new());

        assert!(prices.is_empty());
        assert_eq!(prices.lowest(), None);
        assert_eq!(prices.highest(), None);
        assert_eq!(prices.mean(), None);
        assert!(prices.peak(5).is_empty());
        assert_eq!(prices.current(), None);
    }

    #[test]
    fn mean_is_computed_locally() {
        let mut prices = series(&[
            ("2023-05-01T00:00:00Z", 0.1),
            ("2023-05-01T01:00:00Z", 0.2),
            ("2023-05-01T02:00:00Z", 0.6),
        ]);
        prices.average = Some(0.5);

        assert!((prices.mean().unwrap() - 0.3).abs() < 1e-12);
    }

    #[test]
    fn thresholds_are_strict() {
        let prices = series(&[
            ("2023-05-01T00:00:00Z", 0.1),
            ("2023-05-01T01:00:00Z", 0.2),
            ("2023-05-01T02:00:00Z", 0.3),
        ]);

        assert_eq!(amounts(&prices.above(0.15)), [0.2, 0.3]);
        assert_eq!(amounts(&prices.above(0.2)), [0.3]);
        assert_eq!(amounts(&prices.below(0.25)), [0.1, 0.2]);
        assert_eq!(amounts(&prices.below(0.2)), [0.1]);
    }

    #[test]
    fn peak_and_valley() {
        let prices = series(&[
            ("2023-05-01T00:00:00Z", 0.1),
            ("2023-05-01T01:00:00Z", 0.3),
            ("2023-05-01T02:00:00Z", 0.2),
        ]);

        assert_eq!(amounts(&prices.peak(2)), [0.3, 0.2]);
        assert_eq!(amounts(&prices.valley(2)), [0.1, 0.2]);
        assert_eq!(prices.peak(10).len(), 3);
        assert!(prices.valley(0).is_empty());
    }

    #[test]
    fn peak_keeps_the_order_of_equal_prices() {
        let prices = series(&[
            ("2023-05-01T00:00:00Z", 0.2),
            ("2023-05-01T01:00:00Z", 0.3),
            ("2023-05-01T02:00:00Z", 0.2),
        ]);

        let peak = prices.peak(3);
        assert_eq!(peak[1].reading_date, ts("2023-05-01T00:00:00Z"));
        assert_eq!(peak[2].reading_date, ts("2023-05-01T02:00:00Z"));
    }

    #[test]
    fn hours_are_local_to_the_time_zone() {
        // 06:00 UTC is 08:00 in Amsterdam during summer time (CEST, UTC+2).
        let prices = series(&[
            ("2023-05-01T06:00:00Z", 0.1),
            ("2023-05-01T07:00:00Z", 0.12),
            ("2023-05-01T08:00:00Z", 0.15),
            ("2023-05-01T09:00:00Z", 0.18),
        ]);

        assert_eq!(
            amounts(&prices.at_hours(&[8, 10], &amsterdam())),
            [0.1, 0.15]
        );
        assert_eq!(amounts(&prices.at_hours(&[8, 10], &TimeZone::UTC)), [0.15]);
    }

    #[test]
    fn hours_follow_winter_time() {
        // 23:00 UTC on 14 January is midnight in Amsterdam (CET, UTC+1).
        let prices = series(&[("2024-01-14T23:00:00Z", 0.2)]);

        assert_eq!(prices.at_hours(&[0], &amsterdam()).len(), 1);
    }

    #[test]
    fn price_at_finds_the_price_that_applies() {
        let mut prices = series(&[
            ("2024-01-15T10:00:00Z", 0.1),
            ("2024-01-15T11:00:00Z", 0.2),
            ("2024-01-15T12:00:00Z", 0.3),
        ]);
        prices.till = Some(ts("2024-01-15T12:59:59.999Z"));

        assert_eq!(prices.price_at(ts("2024-01-15T09:59:59Z")), None);
        assert_eq!(
            prices.price_at(ts("2024-01-15T10:00:00Z")).unwrap().price,
            0.1
        );
        assert_eq!(
            prices.price_at(ts("2024-01-15T11:30:00Z")).unwrap().price,
            0.2
        );
        assert_eq!(
            prices
                .price_at(ts("2024-01-15T12:59:59.999Z"))
                .unwrap()
                .price,
            0.3
        );
        assert_eq!(prices.price_at(ts("2024-01-15T13:00:00Z")), None);
    }

    #[test]
    fn price_at_uses_the_interval_without_a_till_date() {
        let mut prices = series(&[("2024-01-15T10:00:00Z", 0.1), ("2024-01-15T10:15:00Z", 0.2)]);
        prices.interval = Some(Interval::Quarter);

        assert_eq!(
            prices.price_at(ts("2024-01-15T10:29:59Z")).unwrap().price,
            0.2
        );
        assert_eq!(prices.price_at(ts("2024-01-15T10:30:00Z")), None);

        prices.interval = None;
        assert_eq!(
            prices.price_at(ts("2024-01-15T18:00:00Z")).unwrap().price,
            0.2
        );
    }

    #[test]
    fn price_at_does_not_assume_sorted_prices() {
        let prices = series(&[
            ("2024-01-15T12:00:00Z", 0.3),
            ("2024-01-15T10:00:00Z", 0.1),
            ("2024-01-15T11:00:00Z", 0.2),
        ]);

        assert_eq!(
            prices.price_at(ts("2024-01-15T11:59:00Z")).unwrap().price,
            0.2
        );
    }

    #[test]
    fn price_at_does_not_stretch_the_last_slot_over_unpublished_hours() {
        // A today+tomorrow query before tomorrow is published: today's 24 hours, with the
        // period (`till`) running to the end of tomorrow.
        let start = ts("2024-01-14T23:00:00Z");
        let mut prices = EnergyPrices::new(
            (0..24)
                .map(|hour| Price::new(start + jiff::SignedDuration::from_hours(hour), 0.1))
                .collect(),
        );
        prices.interval = Some(Interval::Hour);
        prices.till = Some(ts("2024-01-16T22:59:59.999Z"));

        // 23:30 in Amsterdam today is covered by today's last slot...
        assert!(prices.price_at(ts("2024-01-15T22:30:00Z")).is_some());
        // ...but 10:00 tomorrow isn't, and neither is midnight.
        assert_eq!(prices.price_at(ts("2024-01-16T09:00:00Z")), None);
        assert_eq!(prices.price_at(ts("2024-01-15T23:00:00Z")), None);
    }

    #[test]
    fn price_at_returns_none_in_gaps() {
        let mut prices = series(&[("2024-01-15T10:00:00Z", 0.1), ("2024-01-15T12:00:00Z", 0.3)]);
        prices.interval = Some(Interval::Hour);

        assert_eq!(
            prices.price_at(ts("2024-01-15T10:59:59Z")).unwrap().price,
            0.1
        );
        assert_eq!(prices.price_at(ts("2024-01-15T11:30:00Z")), None);
        assert_eq!(
            prices.price_at(ts("2024-01-15T12:00:00Z")).unwrap().price,
            0.3
        );
    }

    #[test]
    fn price_at_caps_a_slot_at_the_till_date() {
        let mut prices = series(&[("2024-01-15T10:15:00Z", 0.2)]);
        prices.interval = Some(Interval::Quarter);
        prices.till = Some(ts("2024-01-15T10:20:00Z"));

        assert!(prices.price_at(ts("2024-01-15T10:20:00Z")).is_some());
        assert_eq!(prices.price_at(ts("2024-01-15T10:25:00Z")), None);
    }

    #[test]
    fn price_at_lets_calendar_intervals_last_until_the_next_price() {
        let mut prices = series(&[("2024-01-14T23:00:00Z", 0.2), ("2024-01-15T23:00:00Z", 0.3)]);
        prices.interval = Some(Interval::Day);
        prices.till = Some(ts("2024-01-16T22:59:59.999Z"));

        assert_eq!(
            prices.price_at(ts("2024-01-15T20:00:00Z")).unwrap().price,
            0.2
        );
        assert_eq!(
            prices.price_at(ts("2024-01-16T20:00:00Z")).unwrap().price,
            0.3
        );
        assert_eq!(prices.price_at(ts("2024-01-16T23:00:00Z")), None);
    }

    #[test]
    fn reading_date_in_a_time_zone() {
        let price = Price::new(ts("2024-07-15T06:00:00Z"), 0.1);

        assert_eq!(price.reading_date_in(&amsterdam()).hour(), 8);
    }

    #[test]
    fn iterates_over_prices() {
        let prices = series(&[("2023-05-01T00:00:00Z", 0.1), ("2023-05-01T01:00:00Z", 0.2)]);

        assert_eq!((&prices).into_iter().count(), 2);
        assert_eq!(
            prices.into_iter().map(|price| price.price).sum::<f64>(),
            0.1 + 0.2
        );
    }
}
