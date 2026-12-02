//! The API's enumerated parameters: the price interval and the energy type.

use std::fmt;
use std::str::FromStr;

use serde::de::{self, Unexpected};
use serde::{Deserialize, Deserializer, Serialize, Serializer};

/// The granularity of the prices the API returns.
///
/// Each variant maps to the numeric code the API's `interval` query parameter and
/// `intervalType` response field use. [`Interval::Hour`] is the default.
///
/// An interval also parses from its name (case-insensitive) or its numeric code, which is
/// convenient for configuration read from environment variables:
///
/// ```
/// use energyzero::Interval;
///
/// assert_eq!("quarter".parse::<Interval>()?, Interval::Quarter);
/// assert_eq!("4".parse::<Interval>()?, Interval::Hour);
/// assert_eq!(Interval::try_from(5)?, Interval::Day);
/// assert_eq!(Interval::Week.code(), 6);
/// # Ok::<(), energyzero::ParseEnumError>(())
/// ```
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default)]
pub enum Interval {
    /// 15-minute prices (code `3`). The API only offers these for electricity, so a gas query at
    /// this interval fails with [`Error::UnsupportedInterval`](crate::Error::UnsupportedInterval).
    Quarter,
    /// Hourly prices (code `4`).
    #[default]
    Hour,
    /// Daily prices (code `5`).
    Day,
    /// Weekly prices (code `6`).
    Week,
    /// Monthly prices (code `7`).
    Month,
    /// Yearly prices (code `8`).
    Year,
}

impl Interval {
    /// Every interval, from the finest to the coarsest.
    pub const ALL: [Self; 6] = [
        Self::Quarter,
        Self::Hour,
        Self::Day,
        Self::Week,
        Self::Month,
        Self::Year,
    ];

    /// The numeric code the API uses for this interval.
    #[must_use]
    pub const fn code(self) -> u8 {
        match self {
            Self::Quarter => 3,
            Self::Hour => 4,
            Self::Day => 5,
            Self::Week => 6,
            Self::Month => 7,
            Self::Year => 8,
        }
    }

    /// The interval for an API code, or `None` for an unknown code.
    #[must_use]
    pub const fn from_code(code: u8) -> Option<Self> {
        match code {
            3 => Some(Self::Quarter),
            4 => Some(Self::Hour),
            5 => Some(Self::Day),
            6 => Some(Self::Week),
            7 => Some(Self::Month),
            8 => Some(Self::Year),
            _ => None,
        }
    }

    /// The interval's lowercase name, such as `"quarter"`.
    #[must_use]
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Quarter => "quarter",
            Self::Hour => "hour",
            Self::Day => "day",
            Self::Week => "week",
            Self::Month => "month",
            Self::Year => "year",
        }
    }

    /// The length of one period, for the intervals whose periods always last equally long.
    ///
    /// Days, weeks, months and years vary in length (daylight saving time makes some days 23 or
    /// 25 hours long), so they return `None`.
    #[must_use]
    pub const fn fixed_duration(self) -> Option<jiff::SignedDuration> {
        match self {
            Self::Quarter => Some(jiff::SignedDuration::from_mins(15)),
            Self::Hour => Some(jiff::SignedDuration::from_hours(1)),
            Self::Day | Self::Week | Self::Month | Self::Year => None,
        }
    }
}

/// The kind of energy to fetch prices for.
///
/// Each variant maps to the numeric code the API's `usageType` query parameter uses.
/// [`EnergyType::Electricity`] is the default.
///
/// ```
/// use energyzero::EnergyType;
///
/// assert_eq!("gas".parse::<EnergyType>()?, EnergyType::Gas);
/// assert_eq!(EnergyType::try_from(1)?, EnergyType::Electricity);
/// assert_eq!(EnergyType::Gas.code(), 3);
/// # Ok::<(), energyzero::ParseEnumError>(())
/// ```
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default)]
pub enum EnergyType {
    /// Electricity (code `1`), priced in euro per kWh.
    #[default]
    Electricity,
    /// Gas (code `3`), priced in euro per m³.
    Gas,
}

impl EnergyType {
    /// Every energy type.
    pub const ALL: [Self; 2] = [Self::Electricity, Self::Gas];

    /// The numeric code the API uses for this energy type.
    #[must_use]
    pub const fn code(self) -> u8 {
        match self {
            Self::Electricity => 1,
            Self::Gas => 3,
        }
    }

    /// The energy type for an API code, or `None` for an unknown code.
    #[must_use]
    pub const fn from_code(code: u8) -> Option<Self> {
        match code {
            1 => Some(Self::Electricity),
            3 => Some(Self::Gas),
            _ => None,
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

/// The error returned when text or a numeric code doesn't name an [`Interval`] or an
/// [`EnergyType`].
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
            expected: "quarter, hour, day, week, month, year (or the codes 3 to 8)",
        }
    }

    fn energy_type(value: impl Into<String>) -> Self {
        Self {
            kind: "energy type",
            value: value.into(),
            expected: "electricity, gas (or the codes 1 and 3)",
        }
    }

    /// The text or code that failed to parse.
    #[must_use]
    pub fn value(&self) -> &str {
        &self.value
    }
}

macro_rules! impl_enum_traits {
    ($type:ident, $error:path) => {
        impl fmt::Display for $type {
            fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
                f.write_str(self.as_str())
            }
        }

        impl FromStr for $type {
            type Err = ParseEnumError;

            /// Parses a name (case-insensitive) or a numeric API code.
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

        /// Serializes as the numeric API code.
        impl Serialize for $type {
            fn serialize<S: Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
                serializer.serialize_u8(self.code())
            }
        }

        /// Deserializes from the numeric API code.
        impl<'de> Deserialize<'de> for $type {
            fn deserialize<D: Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
                let code = u8::deserialize(deserializer)?;

                Self::from_code(code).ok_or_else(|| {
                    de::Error::invalid_value(
                        Unexpected::Unsigned(code.into()),
                        &concat!("a known ", stringify!($type), " code"),
                    )
                })
            }
        }
    };
}

impl_enum_traits!(Interval, ParseEnumError::interval);
impl_enum_traits!(EnergyType, ParseEnumError::energy_type);

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn interval_codes_match_the_api() {
        assert_eq!(Interval::Quarter.code(), 3);
        assert_eq!(Interval::Hour.code(), 4);
        assert_eq!(Interval::Day.code(), 5);
        assert_eq!(Interval::Week.code(), 6);
        assert_eq!(Interval::Month.code(), 7);
        assert_eq!(Interval::Year.code(), 8);
    }

    #[test]
    fn energy_type_codes_match_the_api() {
        assert_eq!(EnergyType::Electricity.code(), 1);
        assert_eq!(EnergyType::Gas.code(), 3);
    }

    #[test]
    fn defaults_are_hourly_electricity() {
        assert_eq!(Interval::default(), Interval::Hour);
        assert_eq!(EnergyType::default(), EnergyType::Electricity);
    }

    #[test]
    fn codes_round_trip() {
        for interval in Interval::ALL {
            assert_eq!(Interval::from_code(interval.code()), Some(interval));
            assert_eq!(Interval::try_from(u8::from(interval)), Ok(interval));
        }
        for energy_type in EnergyType::ALL {
            assert_eq!(EnergyType::from_code(energy_type.code()), Some(energy_type));
            assert_eq!(EnergyType::try_from(u8::from(energy_type)), Ok(energy_type));
        }
    }

    #[test]
    fn unknown_codes_are_rejected() {
        assert_eq!(Interval::from_code(2), None);
        assert_eq!(Interval::from_code(9), None);
        assert_eq!(EnergyType::from_code(2), None);

        let error = Interval::try_from(9).unwrap_err();
        assert_eq!(error.value(), "9");
        assert!(error.to_string().contains("not a valid interval"));
    }

    #[test]
    fn names_and_codes_parse() {
        assert_eq!("quarter".parse(), Ok(Interval::Quarter));
        assert_eq!(" HOUR ".parse(), Ok(Interval::Hour));
        assert_eq!("Year".parse(), Ok(Interval::Year));
        assert_eq!("3".parse(), Ok(Interval::Quarter));
        assert_eq!("gas".parse(), Ok(EnergyType::Gas));
        assert_eq!("Electricity".parse(), Ok(EnergyType::Electricity));
        assert_eq!("1".parse(), Ok(EnergyType::Electricity));
    }

    #[test]
    fn invalid_text_is_rejected() {
        let error = "fortnight".parse::<Interval>().unwrap_err();
        assert_eq!(error.value(), "fortnight");
        assert!(error.to_string().contains("expected one of quarter"));

        assert!("2".parse::<EnergyType>().is_err());
        assert!("water".parse::<EnergyType>().is_err());
        assert!("".parse::<Interval>().is_err());
    }

    #[test]
    fn display_uses_the_lowercase_name() {
        assert_eq!(Interval::Quarter.to_string(), "quarter");
        assert_eq!(EnergyType::Gas.to_string(), "gas");
    }

    #[test]
    fn fixed_durations() {
        assert_eq!(
            Interval::Quarter.fixed_duration(),
            Some(jiff::SignedDuration::from_mins(15))
        );
        assert_eq!(
            Interval::Hour.fixed_duration(),
            Some(jiff::SignedDuration::from_hours(1))
        );
        assert_eq!(Interval::Day.fixed_duration(), None);
    }

    #[test]
    fn serde_uses_numeric_codes() {
        assert_eq!(serde_json::to_string(&Interval::Quarter).unwrap(), "3");
        assert_eq!(serde_json::to_string(&EnergyType::Gas).unwrap(), "3");
        assert_eq!(
            serde_json::from_str::<Interval>("7").unwrap(),
            Interval::Month
        );
        assert_eq!(
            serde_json::from_str::<EnergyType>("1").unwrap(),
            EnergyType::Electricity
        );
        assert!(serde_json::from_str::<Interval>("42").is_err());
        assert!(serde_json::from_str::<EnergyType>("\"gas\"").is_err());
    }
}
