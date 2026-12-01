//! Tests against the live EnergyZero API. They're ignored by default; run them with
//! `cargo test --test live -- --ignored`.

use std::time::Duration;

use energyzero::jiff::civil::date;
use energyzero::{EnergyType, EnergyZero, Interval, PriceQuery};

fn client() -> EnergyZero {
    // The live API sometimes takes tens of seconds to answer.
    EnergyZero::builder()
        .timeout(Duration::from_secs(90))
        .build()
        .expect("the client builds")
}

#[tokio::test]
#[ignore = "calls the live EnergyZero API"]
async fn fetches_hourly_electricity_prices_for_a_past_day() {
    let prices = client()
        .energy_prices(PriceQuery::day(date(2026, 11, 30)))
        .await
        .expect("the API returns prices");

    assert_eq!(prices.len(), 24);
    assert_eq!(prices.interval, Some(Interval::Hour));
    assert!(prices.average.is_some());
}

#[tokio::test]
#[ignore = "calls the live EnergyZero API"]
async fn fetches_the_current_gas_price() {
    let price = client()
        .current_price(PriceQuery::today().energy_type(EnergyType::Gas))
        .await
        .expect("a gas price applies now");

    assert!(price.price > 0.0);
}
