//! Tests against the live EnergyZero API. They're ignored by default; run them with
//! `cargo test --test live -- --ignored`.

use energyzero::jiff::Timestamp;
use energyzero::jiff::ToSpan;
use energyzero::jiff::tz::TimeZone;
use energyzero::{EnergyType, EnergyZero, Interval, PriceOptions, PriceQuery, PriceType};

/// A day whose prices are published for good: a week ago, in Amsterdam.
fn last_week() -> energyzero::jiff::civil::Date {
    let amsterdam = TimeZone::get("Europe/Amsterdam").unwrap();

    amsterdam
        .to_datetime(Timestamp::now())
        .date()
        .checked_sub(7.days())
        .unwrap()
}

#[tokio::test]
#[ignore = "calls the live EnergyZero API"]
async fn fetches_quarter_hour_and_hourly_electricity_prices() {
    let client = EnergyZero::new().unwrap();
    let day = PriceQuery::day(last_week());

    let quarters = client
        .energy_prices(day.interval(Interval::Quarter))
        .await
        .expect("the API returns quarter-hour prices");
    let hours = client
        .energy_prices(day.price_type(PriceType::AllInWithVat))
        .await
        .expect("the API returns hourly prices");

    // 92 or 100 on the days the clocks change.
    assert!(
        [92, 96, 100].contains(&quarters.len()),
        "{}",
        quarters.len()
    );
    assert_eq!(hours.len() * 4, quarters.len());
    assert!(hours.lowest().unwrap().price > 0.0);
}

#[tokio::test]
#[ignore = "calls the live EnergyZero API"]
async fn fetches_the_current_prices() {
    let client = EnergyZero::new().unwrap();
    let now = Timestamp::now();

    let electricity = client
        .current_price(PriceOptions::new())
        .await
        .expect("an electricity price applies now");
    let gas = client
        .current_price(PriceOptions::new().energy_type(EnergyType::Gas))
        .await
        .expect("a gas price applies now");

    assert!(electricity.contains(now), "{electricity:?}");
    assert!(gas.contains(now), "{gas:?}");
    assert!(gas.price > 0.0);
}
