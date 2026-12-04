//! Tests against the live EnergyZero API. They're ignored by default; run them with
//! `cargo test --test live -- --ignored`.

use energyzero::jiff::Timestamp;
use energyzero::jiff::ToSpan;
use energyzero::jiff::tz::TimeZone;
use energyzero::{EnergyType, EnergyZero, Interval, Price, PriceOptions, PriceQuery, PriceType};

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

/// Fetches the current price, and checks that its slot covers a moment during the call: the
/// client reads the time after the response, so a slot may end or start while it runs.
async fn current_price(client: &EnergyZero, options: PriceOptions) -> Price {
    let before = Timestamp::now();
    let price = client
        .current_price(options)
        .await
        .expect("a price applies now");
    let after = Timestamp::now();

    assert!(
        price.start <= after && before < price.end,
        "{price:?} doesn't cover any moment from {before} to {after}"
    );

    price
}

#[tokio::test]
#[ignore = "calls the live EnergyZero API"]
async fn fetches_the_current_prices() {
    let client = EnergyZero::new().unwrap();

    current_price(&client, PriceOptions::new()).await;
    let gas = current_price(&client, PriceOptions::new().energy_type(EnergyType::Gas)).await;

    assert!(gas.price > 0.0);
}
