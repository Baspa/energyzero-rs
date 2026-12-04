//! The API's enumerated parameters: the interval, the energy type and the price type.

use std::fmt;
use std::str::FromStr;

use serde::de::{self, Unexpected};
use serde::{Deserialize, Deserializer, Serialize, Serializer};

/// The length of the slots a price covers.
///
/// Electricity is priced per [`Quarter`](Self::Quarter) or [`Hour`](Self::Hour) (the default);
/// gas only per [`Day`](Self::Day), a gas day from 06:00 to 06:00 Dutch time. Asking for any
/// other combination fails with [`Error::UnsupportedInterval`](crate::Error::UnsupportedInterval)
/// before a request is sent.
///
/// An interval parses from its name (case-insensitive) or the numeric value the PHP package
/// uses, which is convenient for configuration read from environment variables:
///
/// ```
/// use energyzero::Interval;
///
/// assert_eq!("quarter".parse::<Interval>()?, Interval::Quarter);
/// assert_eq!("4".parse::<Interval>()?, Interval::Hour);
/// assert_eq!(Interval::try_from(5)?, Interval::Day);
/// assert_eq!(Interval::Quarter.api_value(), "INTERVAL_QUARTER");
/// # Ok::<(), energyzero::ParseEnumError>(())
/// ```
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default)]
pub enum Interval {
    /// 15-minute prices (code `3`), for electricity.
    Quarter,
    /// Hourly prices (code `4`), for electricity. The API averages the hour's four quarters.
    #[default]
    Hour,
    /// Daily prices (code `5`), for gas: one price per gas day, from 06:00 to 06:00 Dutch time.
    Day,
}

impl Interval {
    /// Every interval, from the shortest to the longest.
    pub const ALL: [Self; 3] = [Self::Quarter, Self::Hour, Self::Day];

    /// The numeric value of this interval in the PHP package (and the old API).
    #[must_use]
    pub const fn code(self) -> u8 {
        match self {
            Self::Quarter => 3,
            Self::Hour => 4,
            Self::Day => 5,
        }
    }

    /// The interval for a numeric value, or `None` for an unknown value.
    #[must_use]
    pub const fn from_code(code: u8) -> Option<Self> {
        match code {
            3 => Some(Self::Quarter),
            4 => Some(Self::Hour),
            5 => Some(Self::Day),
            _ => None,
        }
    }

    /// The value the API's `interval` parameter takes, such as `"INTERVAL_QUARTER"`.
    #[must_use]
    pub const fn api_value(self) -> &'static str {
        match self {
            Self::Quarter => "INTERVAL_QUARTER",
            Self::Hour => "INTERVAL_HOUR",
            Self::Day => "INTERVAL_DAY",
        }
    }

    /// The interval's lowercase name, such as `"quarter"`.
    #[must_use]
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Quarter => "quarter",
            Self::Hour => "hour",
            Self::Day => "day",
        }
    }
}

/// The kind of energy to fetch prices for. [`EnergyType::Electricity`] is the default.
///
/// ```
/// use energyzero::EnergyType;
///
/// assert_eq!("gas".parse::<EnergyType>()?, EnergyType::Gas);
/// assert_eq!(EnergyType::try_from(1)?, EnergyType::Electricity);
/// assert_eq!(EnergyType::Gas.api_value(), "ENERGY_TYPE_GAS");
/// # Ok::<(), energyzero::ParseEnumError>(())
/// ```
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default)]
pub enum EnergyType {
    /// Electricity (code `1`), priced in euro per kWh, per quarter-hour or hour.
    #[default]
    Electricity,
    /// Gas (code `3`), priced in euro per m³, per gas day.
    Gas,
}

impl EnergyType {
    /// Every energy type.
    pub const ALL: [Self; 2] = [Self::Electricity, Self::Gas];

    /// The numeric value of this energy type in the PHP package (and the old API).
    #[must_use]
    pub const fn code(self) -> u8 {
        match self {
            Self::Electricity => 1,
            Self::Gas => 3,
        }
    }

    /// The energy type for a numeric value, or `None` for an unknown value.
    #[must_use]
    pub const fn from_code(code: u8) -> Option<Self> {
        match code {
            1 => Some(Self::Electricity),
            3 => Some(Self::Gas),
            _ => None,
        }
    }

    /// The value the API's `energyType` parameter takes, such as `"ENERGY_TYPE_GAS"`.
    #[must_use]
    pub const fn api_value(self) -> &'static str {
        match self {
            Self::Electricity => "ENERGY_TYPE_ELECTRICITY",
            Self::Gas => "ENERGY_TYPE_GAS",
        }
    }

    /// The energy type's lowercase name, such as `"gas"`.
    #[must_use]
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Electricity => "electricity",
            Self::Gas => "gas",
        }
    }
}

/// Which price to read: the market price or the all-in price, with or without VAT.
///
/// Every response holds all four; [`PriceType::MarketWithVat`] is the default.
///
/// ```
/// use energyzero::PriceType;
///
/// assert_eq!("all_in_with_vat".parse::<PriceType>()?, PriceType::AllInWithVat);
/// assert_eq!("base".parse::<PriceType>()?, PriceType::Market);
/// assert_eq!(PriceType::MarketWithVat.key(), "base_with_vat");
/// # Ok::<(), energyzero::ParseEnumError>(())
/// ```
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default)]
pub enum PriceType {
    /// The market price, without VAT (the API's `base`).
    Market,
    /// The market price with 21% VAT (the API's `base_with_vat`).
    #[default]
    MarketWithVat,
    /// The all-in price as EnergyZero calculates it: the market price plus energy tax and
    /// surcharges, without VAT (the API's `all_in`).
    AllIn,
    /// The all-in price with 21% VAT (the API's `all_in_with_vat`).
    AllInWithVat,
}

impl PriceType {
    /// Every price type.
    pub const ALL: [Self; 4] = [
        Self::Market,
        Self::MarketWithVat,
        Self::AllIn,
        Self::AllInWithVat,
    ];

    /// The key of this price type's list in the API's response, such as `"base_with_vat"`.
    #[must_use]
    pub const fn key(self) -> &'static str {
        match self {
            Self::Market => "base",
            Self::MarketWithVat => "base_with_vat",
            Self::AllIn => "all_in",
            Self::AllInWithVat => "all_in_with_vat",
        }
    }

    /// The price type's snake-case name, such as `"market_with_vat"`.
    #[must_use]
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Market => "market",
            Self::MarketWithVat => "market_with_vat",
            Self::AllIn => "all_in",
            Self::AllInWithVat => "all_in_with_vat",
        }
    }

    /// Whether the price includes VAT.
    #[must_use]
    pub const fn includes_vat(self) -> bool {
        matches!(self, Self::MarketWithVat | Self::AllInWithVat)
    }
}

/// The error returned when text or a numeric value doesn't name an [`Interval`], an
/// [`EnergyType`] or a [`PriceType`].
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
#[error("`{value}` is not a valid {kind}; expected one of {expected}")]
pub struct ParseEnumError {
    kind: &'static str,
    value: String,
    expected: &'static str,
}

impl ParseEnumError {
    fn interval(value: impl Into<String>) -> Self {
        Self {
            kind: "interval",
            value: value.into(),
            expected: "quarter, hour, day (or the codes 3 to 5)",
        }
    }

    fn energy_type(value: impl Into<String>) -> Self {
        Self {
            kind: "energy type",
            value: value.into(),
            expected: "electricity, gas (or the codes 1 and 3)",
        }
    }

    fn price_type(value: impl Into<String>) -> Self {
        Self {
            kind: "price type",
            value: value.into(),
            expected: "market, market_with_vat, all_in, all_in_with_vat (or the API keys base \
                       and base_with_vat)",
        }
    }

    /// The text or value that failed to parse.
    #[must_use]
    pub fn value(&self) -> &str {
        &self.value
    }
}

macro_rules! impl_coded_enum {
    ($type:ident, $error:path) => {
        impl fmt::Display for $type {
            fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
                f.write_str(self.as_str())
            }
        }

        impl FromStr for $type {
            type Err = ParseEnumError;

            /// Parses a name (case-insensitive) or a numeric value.
            fn from_str(text: &str) -> Result<Self, Self::Err> {
                let trimmed = text.trim();

                if let Ok(code) = trimmed.parse::<u8>() {
                    return Self::from_code(code).ok_or_else(|| $error(text));
                }

                Self::ALL
                    .into_iter()
                    .find(|variant| variant.as_str().eq_ignore_ascii_case(trimmed))
                    .ok_or_else(|| $error(text))
            }
        }

        impl TryFrom<u8> for $type {
            type Error = ParseEnumError;

            fn try_from(code: u8) -> Result<Self, Self::Error> {
                Self::from_code(code).ok_or_else(|| $error(code.to_string()))
            }
        }

        impl From<$type> for u8 {
            fn from(value: $type) -> Self {
                value.code()
            }
        }

        /// Serializes as the numeric value.
        impl Serialize for $type {
            fn serialize<S: Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
                serializer.serialize_u8(self.code())
            }
        }

        /// Deserializes from the numeric value, or in human-readable formats such as JSON also
        /// from anything [`FromStr`] parses: a name or a code as a string.
        impl<'de> Deserialize<'de> for $type {
            fn deserialize<D: Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
                struct Visitor;

                impl de::Visitor<'_> for Visitor {
                    type Value = $type;

                    fn expecting(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
                        formatter.write_str(concat!("a known ", stringify!($type), " name or code"))
                    }

                    fn visit_u64<E: de::Error>(self, code: u64) -> Result<$type, E> {
                        u8::try_from(code)
                            .ok()
                            .and_then($type::from_code)
                            .ok_or_else(|| E::invalid_value(Unexpected::Unsigned(code), &self))
                    }

                    fn visit_i64<E: de::Error>(self, code: i64) -> Result<$type, E> {
                        u8::try_from(code)
                            .ok()
                            .and_then($type::from_code)
                            .ok_or_else(|| E::invalid_value(Unexpected::Signed(code), &self))
                    }

                    fn visit_str<E: de::Error>(self, text: &str) -> Result<$type, E> {
                        text.parse()
                            .map_err(|_| E::invalid_value(Unexpected::Str(text), &self))
                    }
                }

                if deserializer.is_human_readable() {
                    deserializer.deserialize_any(Visitor)
                } else {
                    deserializer.deserialize_u8(Visitor)
                }
            }
        }
    };
}

impl_coded_enum!(Interval, ParseEnumError::interval);
impl_coded_enum!(EnergyType, ParseEnumError::energy_type);

impl fmt::Display for PriceType {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.as_str())
    }
}

impl FromStr for PriceType {
    type Err = ParseEnumError;

    /// Parses a name or an API key, case-insensitively.
    fn from_str(text: &str) -> Result<Self, Self::Err> {
        let trimmed = text.trim();

        Self::ALL
            .into_iter()
            .find(|variant| {
                variant.as_str().eq_ignore_ascii_case(trimmed)
                    || variant.key().eq_ignore_ascii_case(trimmed)
            })
            .ok_or_else(|| ParseEnumError::price_type(text))
    }
}

/// Serializes as the API key, like the PHP package's string-backed enum.
impl Serialize for PriceType {
    fn serialize<S: Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        serializer.serialize_str(self.key())
    }
}

/// Deserializes from anything [`FromStr`] parses: the API key or the name.
impl<'de> Deserialize<'de> for PriceType {
    fn deserialize<D: Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        let text = String::deserialize(deserializer)?;

        text.parse().map_err(|_| {
            de::Error::invalid_value(Unexpected::Str(&text), &"a known PriceType key or name")
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn interval_values_match_the_php_package() {
        assert_eq!(
            Interval::ALL,
            [Interval::Quarter, Interval::Hour, Interval::Day]
        );
        assert_eq!(Interval::Quarter.code(), 3);
        assert_eq!(Interval::Hour.code(), 4);
        assert_eq!(Interval::Day.code(), 5);
        assert_eq!(Interval::Quarter.api_value(), "INTERVAL_QUARTER");
        assert_eq!(Interval::Hour.api_value(), "INTERVAL_HOUR");
        assert_eq!(Interval::Day.api_value(), "INTERVAL_DAY");
    }

    #[test]
    fn energy_type_values_match_the_php_package() {
        assert_eq!(EnergyType::Electricity.code(), 1);
        assert_eq!(EnergyType::Gas.code(), 3);
        assert_eq!(
            EnergyType::Electricity.api_value(),
            "ENERGY_TYPE_ELECTRICITY"
        );
        assert_eq!(EnergyType::Gas.api_value(), "ENERGY_TYPE_GAS");
    }

    #[test]
    fn price_type_keys_are_the_response_keys() {
        let keys: Vec<_> = PriceType::ALL.into_iter().map(PriceType::key).collect();

        assert_eq!(keys, ["base", "base_with_vat", "all_in", "all_in_with_vat"]);
        assert!(PriceType::MarketWithVat.includes_vat());
        assert!(PriceType::AllInWithVat.includes_vat());
        assert!(!PriceType::Market.includes_vat());
        assert!(!PriceType::AllIn.includes_vat());
    }

    #[test]
    fn defaults_are_hourly_electricity_market_prices_with_vat() {
        assert_eq!(Interval::default(), Interval::Hour);
        assert_eq!(EnergyType::default(), EnergyType::Electricity);
        assert_eq!(PriceType::default(), PriceType::MarketWithVat);
    }

    #[test]
    fn codes_round_trip() {
        for interval in Interval::ALL {
            assert_eq!(Interval::try_from(u8::from(interval)), Ok(interval));
        }
        for energy_type in EnergyType::ALL {
            assert_eq!(EnergyType::try_from(u8::from(energy_type)), Ok(energy_type));
        }
    }

    #[test]
    fn removed_and_unknown_codes_are_rejected() {
        // Week, month and year (6 to 8) are gone, as in the PHP package's v3.
        for code in [6, 7, 8, 99] {
            let error = Interval::try_from(code).unwrap_err();
            assert_eq!(error.value(), code.to_string());
        }
        assert!("week".parse::<Interval>().is_err());

        let error = EnergyType::try_from(2).unwrap_err();
        assert!(
            error.to_string().contains("not a valid energy type"),
            "{error}"
        );
    }

    #[test]
    fn names_and_codes_parse() {
        assert_eq!("quarter".parse(), Ok(Interval::Quarter));
        assert_eq!(" HOUR ".parse(), Ok(Interval::Hour));
        assert_eq!("5".parse(), Ok(Interval::Day));
        assert_eq!("gas".parse(), Ok(EnergyType::Gas));
        assert_eq!("1".parse(), Ok(EnergyType::Electricity));
        assert_eq!("market".parse(), Ok(PriceType::Market));
        assert_eq!("All_In".parse(), Ok(PriceType::AllIn));
        assert_eq!("base_with_vat".parse(), Ok(PriceType::MarketWithVat));
        assert_eq!("all_in_with_vat".parse(), Ok(PriceType::AllInWithVat));
    }

    #[test]
    fn invalid_text_is_rejected() {
        let error = "fortnight".parse::<Interval>().unwrap_err();
        assert!(
            error
                .to_string()
                .contains("expected one of quarter, hour, day")
        );

        let error = "retail".parse::<PriceType>().unwrap_err();
        assert_eq!(error.value(), "retail");
        assert!(error.to_string().contains("not a valid price type"));
        assert!("true".parse::<PriceType>().is_err());
    }

    #[test]
    fn display_uses_the_name() {
        assert_eq!(Interval::Quarter.to_string(), "quarter");
        assert_eq!(EnergyType::Gas.to_string(), "gas");
        assert_eq!(PriceType::AllInWithVat.to_string(), "all_in_with_vat");
    }

    #[test]
    fn serde_uses_the_php_package_values() {
        assert_eq!(serde_json::to_string(&Interval::Quarter).unwrap(), "3");
        assert_eq!(serde_json::to_string(&EnergyType::Gas).unwrap(), "3");
        assert_eq!(
            serde_json::to_string(&PriceType::AllIn).unwrap(),
            "\"all_in\""
        );
        assert_eq!(
            serde_json::from_str::<Interval>("5").unwrap(),
            Interval::Day
        );
        assert_eq!(
            serde_json::from_str::<PriceType>("\"base\"").unwrap(),
            PriceType::Market
        );
        assert!(serde_json::from_str::<Interval>("6").is_err());
    }

    #[test]
    fn deserializes_from_what_display_and_from_str_use() {
        for interval in Interval::ALL {
            for json in [
                interval.code().to_string(),
                format!("\"{interval}\""),
                format!("\"{}\"", interval.code()),
            ] {
                assert_eq!(
                    serde_json::from_str::<Interval>(&json).unwrap(),
                    interval,
                    "{json}"
                );
            }
            assert_eq!(
                serde_json::from_value::<Interval>(serde_json::json!(interval.code())).unwrap(),
                interval
            );
        }
        for energy_type in EnergyType::ALL {
            for json in [energy_type.code().to_string(), format!("\"{energy_type}\"")] {
                assert_eq!(
                    serde_json::from_str::<EnergyType>(&json).unwrap(),
                    energy_type,
                    "{json}"
                );
            }
        }
        for price_type in PriceType::ALL {
            for json in [
                format!("\"{}\"", price_type.key()),
                format!("\"{price_type}\""),
            ] {
                assert_eq!(
                    serde_json::from_str::<PriceType>(&json).unwrap(),
                    price_type,
                    "{json}"
                );
            }
        }

        assert_eq!(
            serde_json::from_str::<Interval>("\" Quarter \"").unwrap(),
            Interval::Quarter
        );
        for json in ["6", "-1", "300", "4.0", "\"week\"", "\"\"", "null", "true"] {
            assert!(serde_json::from_str::<Interval>(json).is_err(), "{json}");
        }
        assert!(serde_json::from_str::<EnergyType>("2").is_err());
        assert!(serde_json::from_str::<PriceType>("\"retail\"").is_err());
    }
}
