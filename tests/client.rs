//! The test suite of energyzero-php-api v3.1.0, ported to a mock HTTP server, plus regression
//! tests for this crate's own fixes.
//!
//! The PHP tests replay responses for 13 November 2026; the recorded fixtures here are responses
//! the live API sent for 2 December 2026, so tests that use them expect that day's prices.

mod common;

use std::collections::VecDeque;
use std::sync::Mutex;
use std::time::Duration;

use common::{
    api_error, builder, client, fake_api, fixture, hourly_response, no_prices, pairs,
    prices_response, recorded, requested_dates, sent_param, sent_queries, sent_query,
};
use energyzero::jiff::Timestamp;
use energyzero::jiff::civil::date;
use energyzero::jiff::tz::TimeZone;
use energyzero::reqwest::header::{HeaderMap, HeaderValue};
use energyzero::{
    Clock, DEFAULT_USER_AGENT, EnergyType, EnergyZero, Error, Interval, Price, PriceOptions,
    PriceQuery, PriceType, SystemClock,
};
use serde_json::{Value, json};
use wiremock::matchers::{any, method, path, query_param};
use wiremock::{Mock, MockServer, ResponseTemplate};

fn ts(text: &str) -> Timestamp {
    text.parse().unwrap()
}

fn price(start: &str, end: &str, price: f64) -> Price {
    Price::new(ts(start), ts(end), price)
}

fn starts<'a>(prices: impl IntoIterator<Item = &'a Price>) -> Vec<String> {
    prices
        .into_iter()
        .map(|price| price.start.to_string())
        .collect()
}

/// 13 November 2026, the day the PHP tests request.
fn nov_13() -> PriceQuery {
    PriceQuery::day(date(2026, 11, 13))
}

/// 2 December 2026, the day the recorded fixtures were requested for.
fn dec_2() -> PriceQuery {
    PriceQuery::day(date(2026, 12, 2))
}

/// A recorded error response from `tests/fixtures`.
fn recorded_error(status: u16, name: &str) -> ResponseTemplate {
    ResponseTemplate::new(status).set_body_raw(fixture(name), "application/json")
}

/// A clock that returns `times` in turn and then keeps returning the last one.
fn clock_at(times: &[&str]) -> impl Clock + 'static {
    let times = Mutex::new(times.iter().map(|time| ts(time)).collect::<VecDeque<_>>());

    move || {
        let mut times = times.lock().unwrap();
        if times.len() > 1 {
            times.pop_front().unwrap()
        } else {
            times[0]
        }
    }
}

fn assert_close(actual: f64, expected: f64) {
    assert!(
        (actual - expected).abs() < 1e-12,
        "{actual} is not {expected}"
    );
}

mod example {
    //! `tests/ExampleTest.php`.

    use super::*;

    async fn four_hours() -> MockServer {
        fake_api(vec![(
            "13-11-2026",
            prices_response("2026-11-12T23:00:00Z", &[0.25, 0.75, 0.5, 0.25], 60),
        )])
        .await
    }

    #[tokio::test]
    async fn can_make_a_request() {
        let server = MockServer::start().await;
        Mock::given(method("GET"))
            .and(path("/test"))
            .and(query_param("foo", "bar"))
            .respond_with(ResponseTemplate::new(200).set_body_json(json!({ "data": "test" })))
            .expect(1)
            .mount(&server)
            .await;

        let response: Value = client(&server)
            .request("test", &[("foo", "bar")])
            .await
            .unwrap();

        assert_eq!(response, json!({ "data": "test" }));
    }

    #[tokio::test]
    async fn handles_failed_requests() {
        let server = MockServer::start().await;
        Mock::given(any())
            .respond_with(ResponseTemplate::new(500).set_body_string("Internal Server Error"))
            .mount(&server)
            .await;

        let error = client(&server)
            .request::<Value, _>("test", &[("foo", "bar")])
            .await
            .unwrap_err();

        assert!(error.is_api(), "{error:?}");
        assert!(
            matches!(&error, Error::Status { status, message: None, body }
                if status.as_u16() == 500 && body == "Internal Server Error"),
            "{error:?}"
        );
    }

    #[tokio::test]
    async fn can_get_energy_prices() {
        let server = four_hours().await;

        let prices = client(&server).energy_prices(nov_13()).await.unwrap();

        assert_eq!(
            prices.prices,
            [
                price("2026-11-12T23:00:00Z", "2026-11-13T00:00:00Z", 0.25),
                price("2026-11-13T00:00:00Z", "2026-11-13T01:00:00Z", 0.75),
                price("2026-11-13T01:00:00Z", "2026-11-13T02:00:00Z", 0.5),
                price("2026-11-13T02:00:00Z", "2026-11-13T03:00:00Z", 0.25),
            ]
        );
        assert_eq!(prices.average(), Some(0.4375));
    }

    #[tokio::test]
    async fn can_set_a_default_interval() {
        let server = four_hours().await;

        builder(&server)
            .default_interval(Interval::Quarter)
            .build()
            .unwrap()
            .energy_prices(nov_13())
            .await
            .unwrap();

        assert_eq!(sent_param(&server, "interval").await, "INTERVAL_QUARTER");
    }

    #[tokio::test]
    async fn can_set_a_default_energy_type() {
        let server = four_hours().await;

        builder(&server)
            .default_energy_type(EnergyType::Gas)
            .build()
            .unwrap()
            .energy_prices(nov_13())
            .await
            .unwrap();

        assert_eq!(sent_param(&server, "energyType").await, "ENERGY_TYPE_GAS");
        assert_eq!(sent_param(&server, "interval").await, "INTERVAL_DAY");
    }

    #[tokio::test]
    async fn can_get_prices_for_specific_hours() {
        let server = four_hours().await;

        let prices = client(&server)
            .prices_for_hours(nov_13(), &[1, 2])
            .await
            .unwrap();

        assert_eq!(
            prices,
            [
                price("2026-11-13T00:00:00Z", "2026-11-13T01:00:00Z", 0.75),
                price("2026-11-13T01:00:00Z", "2026-11-13T02:00:00Z", 0.5),
            ]
        );
    }

    #[tokio::test]
    async fn can_get_the_average_price_for_a_period() {
        let server = four_hours().await;

        assert_eq!(
            client(&server).average_price(nov_13()).await.unwrap(),
            0.4375
        );
    }

    #[tokio::test]
    async fn can_get_the_first_lowest_price_for_a_period() {
        let server = four_hours().await;

        let lowest = client(&server).lowest_price(nov_13()).await.unwrap();

        assert_eq!(
            lowest,
            price("2026-11-12T23:00:00Z", "2026-11-13T00:00:00Z", 0.25)
        );
    }

    #[tokio::test]
    async fn can_get_the_highest_price_for_a_period() {
        let server = four_hours().await;

        let highest = client(&server).highest_price(nov_13()).await.unwrap();

        assert_eq!(
            highest,
            price("2026-11-13T00:00:00Z", "2026-11-13T01:00:00Z", 0.75)
        );
    }

    #[tokio::test]
    async fn can_get_prices_above_and_below_a_threshold() {
        let server = four_hours().await;
        let client = client(&server);

        let above = client.prices_above(nov_13(), 0.3).await.unwrap();
        let below = client.prices_below(nov_13(), 0.3).await.unwrap();

        assert_eq!(
            starts(&above),
            ["2026-11-13T00:00:00Z", "2026-11-13T01:00:00Z"]
        );
        assert_eq!(
            starts(&below),
            ["2026-11-12T23:00:00Z", "2026-11-13T02:00:00Z"]
        );
    }

    #[tokio::test]
    async fn can_get_peak_and_valley_hours() {
        let server = four_hours().await;
        let client = client(&server);

        let peak = client.peak_prices(nov_13(), 2).await.unwrap();
        let valley = client.valley_prices(nov_13(), 2).await.unwrap();

        assert_eq!(
            peak.iter().map(|price| price.price).collect::<Vec<_>>(),
            [0.75, 0.5]
        );
        assert_eq!(
            starts(&peak),
            ["2026-11-13T00:00:00Z", "2026-11-13T01:00:00Z"]
        );
        // Ties keep their chronological order.
        assert_eq!(
            starts(&valley),
            ["2026-11-12T23:00:00Z", "2026-11-13T02:00:00Z"]
        );
    }

    #[tokio::test]
    async fn passes_the_interval_and_price_type_through_every_helper() {
        let server = fake_api(vec![(
            "02-12-2026",
            recorded("electricity-quarter-02-12-2026"),
        )])
        .await;
        let client = client(&server);
        let quarters = dec_2().interval(Interval::Quarter);

        let lowest = client
            .lowest_price(quarters.price_type(PriceType::AllIn))
            .await
            .unwrap();
        assert_eq!(
            lowest,
            price("2026-12-02T02:45:00Z", "2026-12-02T03:00:00Z", 0.26103)
        );

        let highest = client
            .highest_price(quarters.price_type(PriceType::AllIn))
            .await
            .unwrap();
        assert_eq!(
            highest,
            price("2026-12-02T17:00:00Z", "2026-12-02T17:15:00Z", 0.41131)
        );

        let average = client
            .average_price(quarters.price_type(PriceType::Market))
            .await
            .unwrap();
        assert_close(average, 0.23032625);

        let above = client
            .prices_above(quarters.price_type(PriceType::AllIn), 0.40)
            .await
            .unwrap();
        assert_eq!(above.len(), 12);

        let below = client
            .prices_below(quarters.price_type(PriceType::MarketWithVat), 0.25)
            .await
            .unwrap();
        assert_eq!(below.len(), 34);

        let peak = client
            .peak_prices(quarters.price_type(PriceType::AllInWithVat), 1)
            .await
            .unwrap();
        assert_eq!(
            peak,
            [price(
                "2026-12-02T17:00:00Z",
                "2026-12-02T17:15:00Z",
                0.4976851
            )]
        );

        let valley = client
            .valley_prices(quarters.price_type(PriceType::Market), 1)
            .await
            .unwrap();
        assert_eq!(
            valley,
            [price(
                "2026-12-02T02:45:00Z",
                "2026-12-02T03:00:00Z",
                0.16942
            )]
        );

        let queries = sent_queries(&server).await;
        assert_eq!(queries.len(), 7);
        for query in queries {
            assert_eq!(
                query,
                pairs(&[
                    ("energyType", "ENERGY_TYPE_ELECTRICITY"),
                    ("date", "02-12-2026"),
                    ("interval", "INTERVAL_QUARTER"),
                ])
            );
        }
    }

    #[test]
    fn interval_enum_has_correct_values() {
        assert_eq!(
            Interval::ALL,
            [Interval::Quarter, Interval::Hour, Interval::Day]
        );
        assert_eq!(
            Interval::ALL.map(Interval::code),
            [3, 4, 5],
            "the PHP enum's values"
        );
        assert_eq!(
            Interval::ALL.map(Interval::api_value),
            ["INTERVAL_QUARTER", "INTERVAL_HOUR", "INTERVAL_DAY"]
        );
    }

    #[test]
    fn energy_type_enum_has_correct_values() {
        assert_eq!(EnergyType::ALL.map(EnergyType::code), [1, 3]);
        assert_eq!(
            EnergyType::ALL.map(EnergyType::api_value),
            ["ENERGY_TYPE_ELECTRICITY", "ENERGY_TYPE_GAS"]
        );
    }

    #[test]
    fn price_type_enum_values_are_the_response_keys() {
        assert_eq!(
            PriceType::ALL.map(PriceType::key),
            ["base", "base_with_vat", "all_in", "all_in_with_vat"]
        );
    }
}

mod public_api {
    //! `tests/PublicApiTest.php`.

    use super::*;

    #[tokio::test]
    async fn gets_quarter_hour_electricity_prices_for_a_dutch_day() {
        let server = fake_api(vec![(
            "02-12-2026",
            recorded("electricity-quarter-02-12-2026"),
        )])
        .await;

        let prices = client(&server)
            .energy_prices(dec_2().interval(Interval::Quarter))
            .await
            .unwrap();

        assert_eq!(prices.len(), 96);
        assert_eq!(
            prices.prices[0],
            price("2026-12-01T23:00:00Z", "2026-12-01T23:15:00Z", 0.2081926)
        );
        assert_eq!(
            prices.prices[95],
            price("2026-12-02T22:45:00Z", "2026-12-02T23:00:00Z", 0.2774651)
        );
        assert_eq!(
            sent_query(&server).await,
            pairs(&[
                ("energyType", "ENERGY_TYPE_ELECTRICITY"),
                ("date", "02-12-2026"),
                ("interval", "INTERVAL_QUARTER"),
            ])
        );
    }

    #[tokio::test]
    async fn gets_hourly_electricity_prices_for_a_dutch_day() {
        let server = fake_api(vec![(
            "02-12-2026",
            recorded("electricity-hour-02-12-2026"),
        )])
        .await;

        let prices = client(&server).energy_prices(dec_2()).await.unwrap();

        assert_eq!(prices.len(), 24);
        assert_eq!(
            prices.prices[0],
            price("2026-12-01T23:00:00Z", "2026-12-02T00:00:00Z", 0.211807475)
        );
        assert_eq!(prices.prices[23].start, ts("2026-12-02T22:00:00Z"));
        assert_eq!(
            sent_query(&server).await,
            pairs(&[
                ("energyType", "ENERGY_TYPE_ELECTRICITY"),
                ("date", "02-12-2026"),
                ("interval", "INTERVAL_HOUR"),
            ])
        );
    }

    #[tokio::test]
    async fn gets_daily_gas_prices_without_an_interval() {
        let server = fake_api(vec![("02-12-2026", recorded("gas-day-02-12-2026"))]).await;

        let prices = client(&server).gas_prices(dec_2()).await.unwrap();

        assert_eq!(
            prices.prices,
            [price(
                "2026-12-02T05:00:00Z",
                "2026-12-03T05:00:00Z",
                0.99079121914784
            )]
        );
        assert_eq!(prices.average(), Some(0.99079121914784));
        assert_eq!(
            sent_query(&server).await,
            pairs(&[
                ("energyType", "ENERGY_TYPE_GAS"),
                ("date", "02-12-2026"),
                ("interval", "INTERVAL_DAY"),
            ])
        );
    }

    #[tokio::test]
    async fn maps_integer_intervals_and_energy_types_to_the_api_values() {
        for (interval, energy_type, api_interval, api_energy_type) in [
            (3, 1, "INTERVAL_QUARTER", "ENERGY_TYPE_ELECTRICITY"),
            (4, 1, "INTERVAL_HOUR", "ENERGY_TYPE_ELECTRICITY"),
            (5, 3, "INTERVAL_DAY", "ENERGY_TYPE_GAS"),
        ] {
            let server = fake_api(vec![(
                "13-11-2026",
                hourly_response("2026-11-12T23:00:00Z", 24),
            )])
            .await;

            client(&server)
                .energy_prices(
                    nov_13()
                        .interval(Interval::try_from(interval).unwrap())
                        .energy_type(EnergyType::try_from(energy_type).unwrap()),
                )
                .await
                .unwrap();

            assert_eq!(sent_param(&server, "interval").await, api_interval);
            assert_eq!(sent_param(&server, "energyType").await, api_energy_type);
        }
    }

    #[tokio::test]
    async fn reads_the_requested_price_type() {
        let electricity = fake_api(vec![(
            "02-12-2026",
            recorded("electricity-quarter-02-12-2026"),
        )])
        .await;
        let gas = fake_api(vec![("02-12-2026", recorded("gas-day-02-12-2026"))]).await;

        for (price_type, quarter_price, gas_price) in [
            (Some(PriceType::Market), 0.17206, 0.818835718304),
            (Some(PriceType::MarketWithVat), 0.2081926, 0.99079121914784),
            (Some(PriceType::AllIn), 0.26367, 1.419495718304),
            (Some(PriceType::AllInWithVat), 0.3190407, 1.71758981914784),
            (None, 0.2081926, 0.99079121914784),
        ] {
            let mut quarters = dec_2().interval(Interval::Quarter);
            let mut gas_day = dec_2();
            if let Some(price_type) = price_type {
                quarters = quarters.price_type(price_type);
                gas_day = gas_day.price_type(price_type);
            }

            let quarter = client(&electricity).energy_prices(quarters).await.unwrap();
            let gas = client(&gas).gas_prices(gas_day).await.unwrap();

            assert_eq!(quarter.prices[0].price, quarter_price, "{price_type:?}");
            assert_eq!(gas.prices[0].price, gas_price, "{price_type:?}");
        }
    }

    #[tokio::test]
    async fn uses_the_default_price_type_when_a_query_sets_none() {
        let server = fake_api(vec![(
            "02-12-2026",
            recorded("electricity-hour-02-12-2026"),
        )])
        .await;
        let client = builder(&server)
            .default_price_type(PriceType::AllIn)
            .build()
            .unwrap();

        let default = client.energy_prices(dec_2()).await.unwrap();
        let explicit = client
            .energy_prices(dec_2().price_type(PriceType::MarketWithVat))
            .await
            .unwrap();

        assert_eq!(default.prices[0].price, 0.2666575);
        assert_eq!(explicit.prices[0].price, 0.211807475);
    }

    #[tokio::test]
    async fn skips_dates_that_an_earlier_response_already_covered() {
        let server = fake_api(vec![
            ("13-11-2026", hourly_response("2026-11-11T23:00:00Z", 48)),
            ("11-11-2026", hourly_response("2026-11-09T23:00:00Z", 48)),
        ])
        .await;

        let prices = client(&server)
            .energy_prices(PriceQuery::new(date(2026, 11, 10), date(2026, 11, 13)))
            .await
            .unwrap();

        assert_eq!(requested_dates(&server).await, ["13-11-2026", "11-11-2026"]);
        assert_eq!(prices.len(), 96);
        assert_eq!(prices.prices[0].start, ts("2026-11-09T23:00:00Z"));
        assert_eq!(prices.prices[95].start, ts("2026-11-13T22:00:00Z"));
    }

    #[tokio::test]
    async fn drops_duplicate_slots_and_slots_outside_the_range() {
        let server = fake_api(vec![
            ("12-11-2026", hourly_response("2026-11-10T23:00:00Z", 72)),
            ("10-11-2026", hourly_response("2026-11-08T23:00:00Z", 72)),
        ])
        .await;

        let prices = client(&server)
            .energy_prices(PriceQuery::new(date(2026, 11, 10), date(2026, 11, 12)))
            .await
            .unwrap();
        let starts = starts(&prices);
        let mut unique = starts.clone();
        unique.sort();
        unique.dedup();

        assert_eq!(requested_dates(&server).await, ["12-11-2026", "10-11-2026"]);
        assert_eq!(starts.len(), 72);
        assert_eq!(starts, unique, "sorted, without duplicates");
        assert_eq!(starts[0], "2026-11-09T23:00:00Z");
        assert_eq!(starts[71], "2026-11-12T22:00:00Z");
    }

    #[tokio::test]
    async fn treats_a_404_as_a_day_without_prices() {
        let server = fake_api(vec![
            ("03-12-2026", no_prices()),
            ("02-12-2026", recorded("electricity-hour-02-12-2026")),
        ])
        .await;

        let prices = client(&server)
            .energy_prices(PriceQuery::new(date(2026, 12, 2), date(2026, 12, 3)))
            .await
            .unwrap();

        // The response for 2 December already holds 3 December's prices.
        assert_eq!(requested_dates(&server).await, ["03-12-2026", "02-12-2026"]);
        assert_eq!(prices.len(), 48);
        assert_eq!(prices.prices[47].start, ts("2026-12-03T22:00:00Z"));
    }

    #[tokio::test]
    async fn fails_with_no_prices_when_no_day_in_the_range_has_prices() {
        let server = fake_api(vec![
            ("05-12-2026", no_prices()),
            (
                "04-12-2026",
                recorded_error(404, "not-published-04-12-2026"),
            ),
        ])
        .await;

        let error = client(&server)
            .energy_prices(PriceQuery::new(date(2026, 12, 4), date(2026, 12, 5)))
            .await
            .unwrap_err();

        assert!(matches!(error, Error::NoPrices), "{error:?}");
        assert!(error.is_no_prices());
        assert_eq!(error.to_string(), "no energy prices found for this period");
        assert_eq!(requested_dates(&server).await, ["05-12-2026", "04-12-2026"]);
    }

    #[tokio::test]
    async fn returns_the_api_message_on_a_400() {
        let server = fake_api(vec![(
            "02-12-2026",
            recorded_error(400, "invalid-interval-electricity-day"),
        )])
        .await;

        let error = client(&server).energy_prices(dec_2()).await.unwrap_err();

        assert_eq!(error.status().map(|status| status.as_u16()), Some(400));
        assert_eq!(
            error.to_string(),
            "the EnergyZero API returned HTTP 400: invalid interval type for electricity: daily"
        );
    }

    #[tokio::test]
    async fn returns_the_current_electricity_price() {
        let server = fake_api(vec![(
            "02-12-2026",
            recorded("electricity-hour-02-12-2026"),
        )])
        .await;
        let client = builder(&server)
            .clock(ts("2026-12-02T09:35:00Z"))
            .build()
            .unwrap();

        let current = client.current_price(PriceOptions::new()).await.unwrap();

        assert_eq!(
            current,
            price("2026-12-02T09:00:00Z", "2026-12-02T10:00:00Z", 0.256613775)
        );
        assert_eq!(requested_dates(&server).await, ["02-12-2026"]);
        assert_eq!(sent_param(&server, "interval").await, "INTERVAL_HOUR");
    }

    #[tokio::test]
    async fn does_not_return_a_slot_that_has_already_ended_as_the_current_price() {
        let server = fake_api(vec![
            ("13-11-2026", no_prices()),
            ("12-11-2026", hourly_response("2026-11-10T23:00:00Z", 48)),
        ])
        .await;
        let client = builder(&server)
            .clock(ts("2026-11-13T09:35:00Z"))
            .build()
            .unwrap();

        let error = client.current_price(PriceOptions::new()).await.unwrap_err();

        assert!(
            matches!(error, Error::PriceNotFound { at } if at == ts("2026-11-13T09:35:00Z")),
            "{error:?}"
        );
        assert!(error.is_no_prices());
        assert_eq!(requested_dates(&server).await, ["13-11-2026", "12-11-2026"]);
    }

    #[tokio::test]
    async fn returns_the_current_quarter_hour_with_a_quarter_default_interval() {
        let server = fake_api(vec![(
            "02-12-2026",
            recorded("electricity-quarter-02-12-2026"),
        )])
        .await;
        let client = builder(&server)
            .default_interval(Interval::Quarter)
            .clock(ts("2026-12-02T10:40:00Z"))
            .build()
            .unwrap();

        let current = client.current_price(PriceOptions::new()).await.unwrap();

        assert_eq!(
            current,
            price("2026-12-02T10:30:00Z", "2026-12-02T10:45:00Z", 0.2571492)
        );
        assert_eq!(sent_param(&server, "interval").await, "INTERVAL_QUARTER");
    }

    #[tokio::test]
    async fn returns_the_gas_day_that_started_yesterday_before_six_dutch_time() {
        let server = fake_api(vec![("02-12-2026", recorded("gas-day-02-12-2026"))]).await;
        let client = builder(&server)
            .clock(ts("2026-12-02T02:00:00Z"))
            .build()
            .unwrap();

        let current = client
            .current_price(PriceOptions::new().energy_type(EnergyType::Gas))
            .await
            .unwrap();

        assert_eq!(
            current,
            price(
                "2026-12-01T05:00:00Z",
                "2026-12-02T05:00:00Z",
                1.01218727845224
            )
        );
        assert_eq!(
            sent_queries(&server).await,
            [pairs(&[
                ("energyType", "ENERGY_TYPE_GAS"),
                ("date", "02-12-2026"),
                ("interval", "INTERVAL_DAY"),
            ])]
        );
    }

    #[tokio::test]
    async fn returns_the_current_gas_price_before_todays_gas_price_is_published() {
        let server = fake_api(vec![
            ("13-11-2026", no_prices()),
            (
                "12-11-2026",
                prices_response("2026-11-11T05:00:00Z", &[0.98, 1.02], 1440),
            ),
        ])
        .await;
        let client = builder(&server)
            .clock(ts("2026-11-13T02:00:00Z"))
            .build()
            .unwrap();

        let current = client
            .current_price(PriceOptions::new().energy_type(EnergyType::Gas))
            .await
            .unwrap();

        assert_eq!(
            current,
            price("2026-11-12T05:00:00Z", "2026-11-13T05:00:00Z", 1.02)
        );
        assert_eq!(requested_dates(&server).await, ["13-11-2026", "12-11-2026"]);
    }

    #[tokio::test]
    async fn returns_todays_gas_day_after_six_dutch_time() {
        let server = fake_api(vec![("02-12-2026", recorded("gas-day-02-12-2026"))]).await;
        let client = builder(&server)
            .clock(ts("2026-12-02T09:00:00Z"))
            .build()
            .unwrap();

        let current = client
            .current_price(
                PriceOptions::new()
                    .price_type(PriceType::Market)
                    .energy_type(EnergyType::Gas),
            )
            .await
            .unwrap();

        assert_eq!(
            current,
            price(
                "2026-12-02T05:00:00Z",
                "2026-12-03T05:00:00Z",
                0.818835718304
            )
        );
    }

    #[tokio::test]
    async fn rejects_hourly_lookups_for_gas_before_sending_a_request() {
        let server = fake_api(vec![]).await;

        let error = client(&server)
            .prices_for_hours(nov_13().energy_type(EnergyType::Gas), &[6])
            .await
            .unwrap_err();

        assert!(
            matches!(
                error,
                Error::UnsupportedInterval {
                    interval: Interval::Hour,
                    energy_type: EnergyType::Gas
                }
            ),
            "{error:?}"
        );
        assert!(error.is_invalid_input());
        assert!(sent_queries(&server).await.is_empty());
    }

    #[tokio::test]
    async fn computes_the_average_of_the_returned_prices_without_rounding() {
        let server = fake_api(vec![(
            "13-11-2026",
            prices_response("2026-11-12T23:00:00Z", &[0.1, 0.2, 0.25], 60),
        )])
        .await;
        let client = client(&server);

        let expected = (0.1 + 0.2 + 0.25) / 3.0;
        assert_eq!(
            client.energy_prices(nov_13()).await.unwrap().average(),
            Some(expected)
        );
        assert_eq!(client.average_price(nov_13()).await.unwrap(), expected);
    }

    #[tokio::test]
    async fn averages_only_the_prices_inside_the_range() {
        let server = fake_api(vec![(
            "02-12-2026",
            recorded("electricity-quarter-02-12-2026"),
        )])
        .await;

        // The response holds 288 quarters of 1 to 3 December.
        let average = client(&server)
            .average_price(dec_2().interval(Interval::Quarter))
            .await
            .unwrap();

        assert_close(average, 0.2786947625);
    }

    #[tokio::test]
    async fn fails_when_the_response_has_no_prices_for_the_price_type() {
        let server = fake_api(vec![(
            "13-11-2026",
            ResponseTemplate::new(200)
                .set_body_json(json!({ "interval": "RESPONSE_INTERVAL_HOUR" })),
        )])
        .await;

        let error = client(&server).energy_prices(nov_13()).await.unwrap_err();

        assert!(error.is_api(), "{error:?}");
        assert_eq!(
            error.to_string(),
            "the EnergyZero API returned no `base_with_vat` prices"
        );
    }

    #[tokio::test]
    async fn fails_when_a_price_has_an_unexpected_format() {
        for entry in [
            json!("0.21"),
            json!({ "price": { "value": "0.21" } }),
            json!({ "start": "soon", "price": { "value": "0.21" } }),
            json!({ "start": "2026-11-12T23:00:00Z", "price": {} }),
            json!({ "start": "2026-11-12T23:00:00Z", "price": { "value": "n/a" } }),
        ] {
            let server = fake_api(vec![(
                "13-11-2026",
                ResponseTemplate::new(200).set_body_json(json!({ "base_with_vat": [entry] })),
            )])
            .await;

            let error = client(&server).energy_prices(nov_13()).await.unwrap_err();

            assert!(
                matches!(&error, Error::UnexpectedResponse { .. })
                    && error
                        .to_string()
                        .starts_with("the EnergyZero API returned a price in an unexpected format"),
                "{entry}: {error:?}"
            );
        }
    }
}

mod error_handling {
    //! `tests/ErrorHandlingTest.php`.

    use super::*;

    #[tokio::test]
    async fn fails_with_the_status_on_a_5xx_response() {
        let server = fake_api(vec![("01-01-2024", ResponseTemplate::new(503))]).await;

        let error = client(&server)
            .energy_prices(PriceQuery::day(date(2024, 1, 1)))
            .await
            .unwrap_err();

        assert!(error.is_api(), "{error:?}");
        assert_eq!(error.status().map(|status| status.as_u16()), Some(503));
        assert_eq!(error.to_string(), "the EnergyZero API returned HTTP 503");
    }

    #[tokio::test]
    async fn fails_with_the_api_message_on_a_4xx_response() {
        let server = fake_api(vec![(
            "01-01-2024",
            api_error(400, 3, "energy type is required"),
        )])
        .await;

        let error = client(&server)
            .energy_prices(PriceQuery::day(date(2024, 1, 1)))
            .await
            .unwrap_err();

        assert!(
            matches!(&error, Error::Status { status, message: Some(message), .. }
                if status.as_u16() == 400 && message == "energy type is required"),
            "{error:?}"
        );
        assert_eq!(
            error.to_string(),
            "the EnergyZero API returned HTTP 400: energy type is required"
        );
    }

    #[tokio::test]
    async fn reports_no_prices_from_request() {
        let server = fake_api(vec![(
            "04-12-2026",
            recorded_error(404, "not-published-04-12-2026"),
        )])
        .await;

        let error = client(&server)
            .request::<Value, _>("prices", &[("date", "04-12-2026")])
            .await
            .unwrap_err();

        assert!(matches!(error, Error::NotPublished { .. }), "{error:?}");
        assert!(error.is_no_prices());
        assert_eq!(error.status().map(|status| status.as_u16()), Some(404));
        assert_eq!(
            error.to_string(),
            "the EnergyZero API has no prices: prices do not span the whole requested date"
        );
    }

    #[tokio::test]
    async fn fails_on_a_404_that_is_not_the_api_reporting_no_prices() {
        for (response, expected) in [
            (
                ResponseTemplate::new(404),
                "the EnergyZero API returned HTTP 404",
            ),
            (
                ResponseTemplate::new(404)
                    .set_body_json(json!({ "code": 3, "message": "bad request" })),
                "the EnergyZero API returned HTTP 404: bad request",
            ),
        ] {
            let server = fake_api(vec![("13-11-2026", response)]).await;

            let error = client(&server).energy_prices(nov_13()).await.unwrap_err();

            assert!(matches!(error, Error::Status { .. }), "{error:?}");
            assert_eq!(error.to_string(), expected);
        }
    }

    #[tokio::test]
    async fn keeps_the_connection_error_as_the_source() {
        // A port that nothing listens on.
        let address = std::net::TcpListener::bind("127.0.0.1:0")
            .unwrap()
            .local_addr()
            .unwrap();
        let client = EnergyZero::builder()
            .base_url(format!("http://{address}/"))
            .build()
            .unwrap();

        let error = client
            .energy_prices(PriceQuery::day(date(2024, 1, 1)))
            .await
            .unwrap_err();

        assert!(error.is_api(), "{error:?}");
        match &error {
            Error::Http(source) => assert!(source.is_connect(), "{source:?}"),
            other => panic!("expected a connection error, got {other:?}"),
        }
        assert!(std::error::Error::source(&error).is_some());
    }

    #[tokio::test]
    async fn fails_when_the_response_is_not_json() {
        let server = fake_api(vec![(
            "01-01-2024",
            ResponseTemplate::new(200).set_body_string("<html>Bad Gateway</html>"),
        )])
        .await;

        let error = client(&server)
            .energy_prices(PriceQuery::day(date(2024, 1, 1)))
            .await
            .unwrap_err();

        assert!(error.is_api(), "{error:?}");
        match error {
            Error::Decode { body, .. } => assert_eq!(body, "<html>Bad Gateway</html>"),
            other => panic!("expected a decode error, got {other:?}"),
        }
    }

    #[tokio::test]
    async fn fails_when_the_json_is_not_an_object() {
        let server = fake_api(vec![(
            "01-01-2024",
            ResponseTemplate::new(200).set_body_raw("null", "application/json"),
        )])
        .await;

        let error = client(&server)
            .energy_prices(PriceQuery::day(date(2024, 1, 1)))
            .await
            .unwrap_err();

        assert!(
            matches!(error, Error::UnexpectedResponse { .. }),
            "{error:?}"
        );
    }

    #[tokio::test]
    async fn reports_no_prices_when_the_api_returns_empty_price_lists() {
        let server = fake_api(vec![(
            "01-01-2024",
            prices_response("2024-01-01T00:00:00Z", &[], 60),
        )])
        .await;

        let error = client(&server)
            .energy_prices(PriceQuery::day(date(2024, 1, 1)))
            .await
            .unwrap_err();

        assert!(matches!(error, Error::NoPrices), "{error:?}");
    }

    #[test]
    fn errors_are_standard_errors() {
        let boxed: Box<dyn std::error::Error + Send + Sync + 'static> = Error::NoPrices.into();

        assert_eq!(boxed.to_string(), "no energy prices found for this period");
    }

    #[tokio::test]
    async fn keeps_the_path_of_a_base_url() {
        let server = MockServer::start().await;
        Mock::given(method("GET"))
            .and(path("/energyzero/prices"))
            .respond_with(hourly_response("2023-12-31T23:00:00Z", 24))
            .expect(1)
            .mount(&server)
            .await;

        let client = EnergyZero::builder()
            .base_url(format!("{}/energyzero/", server.uri()))
            .build()
            .unwrap();

        client
            .energy_prices(PriceQuery::day(date(2024, 1, 1)))
            .await
            .unwrap();
    }

    #[test]
    fn rejects_unknown_interval_and_energy_type_codes() {
        // The removed week, month and year intervals, and codes that never existed.
        for code in [6, 7, 8, 99] {
            let error = Interval::try_from(code).unwrap_err();
            assert!(error.to_string().contains(&code.to_string()), "{error}");
        }

        assert!(EnergyType::try_from(2).is_err());
    }

    #[tokio::test]
    async fn rejects_a_daily_interval_for_electricity_before_sending_a_request() {
        let server = fake_api(vec![]).await;

        // PHP fails at the call; the builder already rejects a daily default interval.
        for error in [
            builder(&server)
                .default_interval(Interval::Day)
                .build()
                .unwrap_err(),
            client(&server)
                .energy_prices(nov_13().interval(Interval::Day))
                .await
                .unwrap_err(),
            client(&server)
                .energy_prices(nov_13().interval(Interval::try_from(5).unwrap()))
                .await
                .unwrap_err(),
        ] {
            assert!(
                matches!(
                    error,
                    Error::UnsupportedInterval {
                        interval: Interval::Day,
                        energy_type: EnergyType::Electricity
                    }
                ),
                "{error:?}"
            );
        }

        assert!(sent_queries(&server).await.is_empty());
    }

    #[tokio::test]
    async fn rejects_any_interval_but_daily_for_gas_before_sending_a_request() {
        let server = fake_api(vec![]).await;
        let client = client(&server);

        for interval in [Interval::Quarter, Interval::Hour] {
            for error in [
                client
                    .gas_prices(nov_13().interval(interval))
                    .await
                    .unwrap_err(),
                client
                    .energy_prices(nov_13().interval(interval).energy_type(EnergyType::Gas))
                    .await
                    .unwrap_err(),
                client
                    .current_price(
                        PriceOptions::new()
                            .interval(interval)
                            .energy_type(EnergyType::Gas),
                    )
                    .await
                    .unwrap_err(),
            ] {
                assert!(
                    matches!(
                        error,
                        Error::UnsupportedInterval { interval: rejected, energy_type: EnergyType::Gas }
                            if rejected == interval
                    ),
                    "{error:?}"
                );
                assert_eq!(
                    error.to_string(),
                    format!(
                        "gas prices aren't available per {interval}; electricity has \
                         quarter-hour and hourly prices, gas only daily prices"
                    )
                );
            }
        }

        assert!(sent_queries(&server).await.is_empty());
    }

    #[tokio::test]
    async fn requests_daily_gas_prices_when_the_default_interval_is_not_daily() {
        let server = fake_api(vec![(
            "01-01-2024",
            prices_response("2024-01-01T05:00:00Z", &[1.1], 1440),
        )])
        .await;

        builder(&server)
            .default_interval(Interval::Quarter)
            .default_energy_type(EnergyType::Gas)
            .build()
            .unwrap()
            .energy_prices(PriceQuery::day(date(2024, 1, 1)))
            .await
            .unwrap();

        assert_eq!(sent_param(&server, "interval").await, "INTERVAL_DAY");
    }

    #[tokio::test]
    async fn rejects_an_end_date_before_the_start_date_before_sending_a_request() {
        let server = fake_api(vec![]).await;

        let error = client(&server)
            .energy_prices(PriceQuery::new(date(2024, 1, 2), date(2024, 1, 1)))
            .await
            .unwrap_err();

        assert!(
            matches!(error, Error::InvalidDateRange { start, end }
                if start == date(2024, 1, 2) && end == date(2024, 1, 1)),
            "{error:?}"
        );
        assert!(error.is_invalid_input());
        assert!(sent_queries(&server).await.is_empty());
    }
}

mod time_zones {
    //! `tests/TimezoneTest.php`.

    use super::*;

    fn tz(name: &str) -> TimeZone {
        TimeZone::get(name).unwrap()
    }

    #[tokio::test]
    async fn requests_the_dutch_day_by_default() {
        let server = fake_api(vec![(
            "13-11-2026",
            hourly_response("2026-11-11T23:00:00Z", 48),
        )])
        .await;

        let prices = client(&server).energy_prices(nov_13()).await.unwrap();

        assert_eq!(requested_dates(&server).await, ["13-11-2026"]);
        assert_eq!(prices.len(), 24);
        assert_eq!(prices.prices[0].start, ts("2026-11-12T23:00:00Z"));
        assert_eq!(prices.prices[23].start, ts("2026-11-13T22:00:00Z"));
    }

    #[tokio::test]
    async fn keeps_a_summer_day_with_the_cest_offset() {
        let server = fake_api(vec![(
            "15-07-2026",
            hourly_response("2026-07-13T22:00:00Z", 48),
        )])
        .await;

        let prices = client(&server)
            .energy_prices(PriceQuery::day(date(2026, 7, 15)))
            .await
            .unwrap();

        assert_eq!(prices.len(), 24);
        assert_eq!(prices.prices[0].start, ts("2026-07-14T22:00:00Z"));
        assert_eq!(prices.prices[23].start, ts("2026-07-15T21:00:00Z"));
    }

    #[tokio::test]
    async fn keeps_all_25_hours_of_the_day_the_clocks_go_back() {
        let server = fake_api(vec![(
            "25-10-2026",
            hourly_response("2026-10-23T22:00:00Z", 49),
        )])
        .await;

        let prices = client(&server)
            .energy_prices(PriceQuery::day(date(2026, 10, 25)))
            .await
            .unwrap();

        assert_eq!(prices.len(), 25);
        assert_eq!(prices.prices[0].start, ts("2026-10-24T22:00:00Z"));
        assert_eq!(prices.prices[24].start, ts("2026-10-25T22:00:00Z"));
    }

    #[tokio::test]
    async fn interprets_dates_in_a_configured_time_zone() {
        let server = fake_api(vec![(
            "14-11-2026",
            hourly_response("2026-11-12T23:00:00Z", 48),
        )])
        .await;

        let prices = builder(&server)
            .time_zone(TimeZone::UTC)
            .build()
            .unwrap()
            .energy_prices(nov_13())
            .await
            .unwrap();

        assert_eq!(requested_dates(&server).await, ["14-11-2026"]);
        assert_eq!(prices.len(), 24);
        assert_eq!(prices.prices[0].start, ts("2026-11-13T00:00:00Z"));
        assert_eq!(prices.prices[23].start, ts("2026-11-13T23:00:00Z"));
    }

    #[tokio::test]
    async fn returns_the_part_of_a_day_in_another_time_zone_that_is_published() {
        let server = fake_api(vec![
            ("14-11-2026", no_prices()),
            ("13-11-2026", hourly_response("2026-11-11T23:00:00Z", 48)),
        ])
        .await;

        let prices = builder(&server)
            .time_zone(TimeZone::UTC)
            .build()
            .unwrap()
            .energy_prices(nov_13())
            .await
            .unwrap();

        assert_eq!(requested_dates(&server).await, ["14-11-2026", "13-11-2026"]);
        assert_eq!(prices.len(), 23);
        assert_eq!(prices.prices[0].start, ts("2026-11-13T00:00:00Z"));
        assert_eq!(prices.prices[22].start, ts("2026-11-13T22:00:00Z"));
    }

    #[tokio::test]
    async fn interprets_dates_in_london() {
        let server = fake_api(vec![(
            "16-07-2026",
            hourly_response("2026-07-14T22:00:00Z", 48),
        )])
        .await;

        let prices = builder(&server)
            .time_zone(tz("Europe/London"))
            .build()
            .unwrap()
            .energy_prices(PriceQuery::day(date(2026, 7, 15)))
            .await
            .unwrap();

        assert_eq!(requested_dates(&server).await, ["16-07-2026"]);
        assert_eq!(prices.len(), 24);
        assert_eq!(prices.prices[0].start, ts("2026-07-14T23:00:00Z"));
        assert_eq!(prices.prices[23].start, ts("2026-07-15T22:00:00Z"));
    }

    #[tokio::test]
    async fn returns_prices_for_dutch_hours() {
        let server = fake_api(vec![(
            "13-11-2026",
            hourly_response("2026-11-11T23:00:00Z", 48),
        )])
        .await;

        let prices = client(&server)
            .prices_for_hours(nov_13(), &[0, 8, 23])
            .await
            .unwrap();

        assert_eq!(
            starts(&prices),
            [
                "2026-11-12T23:00:00Z",
                "2026-11-13T07:00:00Z",
                "2026-11-13T22:00:00Z"
            ]
        );
        assert_eq!(sent_param(&server, "interval").await, "INTERVAL_HOUR");
    }

    #[tokio::test]
    async fn prices_for_hours_are_hourly_whatever_the_interval() {
        let server = fake_api(vec![(
            "13-11-2026",
            hourly_response("2026-11-11T23:00:00Z", 48),
        )])
        .await;

        builder(&server)
            .default_interval(Interval::Quarter)
            .build()
            .unwrap()
            .prices_for_hours(nov_13().interval(Interval::Quarter), &[8])
            .await
            .unwrap();

        assert_eq!(sent_param(&server, "interval").await, "INTERVAL_HOUR");
    }

    #[tokio::test]
    async fn returns_both_slots_for_the_repeated_hour_on_the_day_the_clocks_go_back() {
        let server = fake_api(vec![(
            "25-10-2026",
            hourly_response("2026-10-23T22:00:00Z", 49),
        )])
        .await;

        let prices = client(&server)
            .prices_for_hours(PriceQuery::day(date(2026, 10, 25)), &[2, 3])
            .await
            .unwrap();

        assert_eq!(
            starts(&prices),
            [
                "2026-10-25T00:00:00Z",
                "2026-10-25T01:00:00Z",
                "2026-10-25T02:00:00Z"
            ]
        );
    }

    #[tokio::test]
    async fn returns_prices_for_hours_in_a_configured_time_zone() {
        let server = fake_api(vec![(
            "14-11-2026",
            hourly_response("2026-11-12T23:00:00Z", 48),
        )])
        .await;

        let prices = builder(&server)
            .time_zone(TimeZone::UTC)
            .build()
            .unwrap()
            .prices_for_hours(nov_13(), &[8])
            .await
            .unwrap();

        assert_eq!(starts(&prices), ["2026-11-13T08:00:00Z"]);
    }

    #[tokio::test]
    async fn returns_the_slot_that_contains_now() {
        for (case, now, date, first_slot, hours, expected) in [
            (
                "morning in winter",
                "2026-11-13T09:35:00Z",
                "13-11-2026",
                "2026-11-11T23:00:00Z",
                48,
                "2026-11-13T09:00:00Z",
            ),
            (
                "just after Dutch midnight",
                "2026-11-12T23:10:00Z",
                "13-11-2026",
                "2026-11-11T23:00:00Z",
                48,
                "2026-11-12T23:00:00Z",
            ),
            (
                "last hour of the Dutch day",
                "2026-11-13T22:59:59Z",
                "13-11-2026",
                "2026-11-11T23:00:00Z",
                48,
                "2026-11-13T22:00:00Z",
            ),
            (
                "exactly at the start of a slot",
                "2026-11-13T10:00:00Z",
                "13-11-2026",
                "2026-11-11T23:00:00Z",
                48,
                "2026-11-13T10:00:00Z",
            ),
            (
                "first 02:00 on the DST day",
                "2026-10-25T00:30:00Z",
                "25-10-2026",
                "2026-10-23T22:00:00Z",
                49,
                "2026-10-25T00:00:00Z",
            ),
            (
                "second 02:00 on the DST day",
                "2026-10-25T01:30:00Z",
                "25-10-2026",
                "2026-10-23T22:00:00Z",
                49,
                "2026-10-25T01:00:00Z",
            ),
        ] {
            let server = fake_api(vec![(date, hourly_response(first_slot, hours))]).await;
            let client = builder(&server).clock(ts(now)).build().unwrap();

            let current = client.current_price(PriceOptions::new()).await.unwrap();

            assert_eq!(current.start, ts(expected), "{case}");
            assert_eq!(requested_dates(&server).await, [date], "{case}");
        }
    }

    #[tokio::test]
    async fn returns_the_slot_that_contains_now_in_a_configured_time_zone() {
        let server = fake_api(vec![(
            "14-11-2026",
            hourly_response("2026-11-12T23:00:00Z", 48),
        )])
        .await;
        let client = builder(&server)
            .time_zone(TimeZone::UTC)
            .clock(ts("2026-11-13T23:30:00Z"))
            .build()
            .unwrap();

        let current = client.current_price(PriceOptions::new()).await.unwrap();

        assert_eq!(current.start, ts("2026-11-13T23:00:00Z"));
        assert_eq!(requested_dates(&server).await, ["14-11-2026"]);
    }

    #[tokio::test]
    async fn returns_the_current_slot_just_after_midnight_with_a_half_hour_offset() {
        let server = fake_api(vec![(
            "12-11-2026",
            hourly_response("2026-11-10T23:00:00Z", 48),
        )])
        .await;
        let client = builder(&server)
            .time_zone(tz("Asia/Kolkata"))
            .clock(ts("2026-11-12T18:45:00Z"))
            .build()
            .unwrap();

        let current = client.current_price(PriceOptions::new()).await.unwrap();

        assert_eq!(current.start, ts("2026-11-12T18:00:00Z"));
        assert_eq!(requested_dates(&server).await, ["12-11-2026"]);
    }

    #[test]
    fn uses_the_system_time_by_default() {
        let before = Timestamp::now();
        let now = SystemClock.now();
        let after = Timestamp::now();

        assert!(before <= now && now <= after);
    }
}

mod fixes {
    //! Regression tests for this crate's own fixes.

    use super::*;

    #[tokio::test]
    async fn the_current_price_is_looked_up_when_the_response_arrives() {
        let server = fake_api(vec![(
            "02-12-2026",
            recorded("electricity-hour-02-12-2026"),
        )])
        .await;
        // The request starts in the 09:00 slot, and the response arrives in the 10:00 slot.
        let client = builder(&server)
            .clock(clock_at(&["2026-12-02T09:59:59Z", "2026-12-02T10:00:00Z"]))
            .build()
            .unwrap();

        let current = client.current_price(PriceOptions::new()).await.unwrap();

        assert_eq!(current.start, ts("2026-12-02T10:00:00Z"));
        assert_eq!(requested_dates(&server).await, ["02-12-2026"]);
    }

    #[tokio::test]
    async fn the_current_price_follows_midnight_during_a_request() {
        let server = fake_api(vec![
            // 30 November and 1 December only: 2 December isn't published in this response.
            ("01-12-2026", hourly_response("2026-11-29T23:00:00Z", 48)),
            ("02-12-2026", recorded("electricity-hour-02-12-2026")),
        ])
        .await;
        // 23:59:59 on 1 December in Amsterdam, then 00:00:01 on 2 December.
        let client = builder(&server)
            .clock(clock_at(&["2026-12-01T22:59:59Z", "2026-12-01T23:00:01Z"]))
            .build()
            .unwrap();

        let current = client.current_price(PriceOptions::new()).await.unwrap();

        assert_eq!(
            current,
            price("2026-12-01T23:00:00Z", "2026-12-02T00:00:00Z", 0.211807475)
        );
        assert_eq!(requested_dates(&server).await, ["01-12-2026", "02-12-2026"]);
    }

    #[tokio::test]
    async fn the_current_slot_of_fetched_prices_follows_the_clients_clock() {
        let server = fake_api(vec![(
            "02-12-2026",
            recorded("electricity-quarter-02-12-2026"),
        )])
        .await;
        let client = builder(&server)
            .clock(ts("2026-12-02T10:40:00Z"))
            .build()
            .unwrap();

        let prices = client
            .energy_prices(dec_2().interval(Interval::Quarter))
            .await
            .unwrap();

        assert_eq!(client.now(), ts("2026-12-02T10:40:00Z"));
        assert_eq!(
            prices.price_at(client.now()),
            Some(price(
                "2026-12-02T10:30:00Z",
                "2026-12-02T10:45:00Z",
                0.2571492
            ))
        );
    }

    #[tokio::test]
    async fn a_slot_ends_where_the_next_one_starts() {
        let server = fake_api(vec![(
            "02-12-2026",
            recorded("electricity-quarter-02-12-2026"),
        )])
        .await;
        let prices = client(&server)
            .energy_prices(dec_2().interval(Interval::Quarter))
            .await
            .unwrap();

        let at = ts("2026-12-02T10:45:00Z");
        assert_eq!(prices.price_at(at).unwrap().start, at);
        assert_eq!(
            prices
                .price_at(ts("2026-12-02T10:44:59.999Z"))
                .unwrap()
                .start,
            ts("2026-12-02T10:30:00Z")
        );
        // Nothing covers the instant the last slot ends.
        assert_eq!(prices.price_at(ts("2026-12-02T23:00:00Z")), None);
    }

    /// Answers one connection with `response` and closes it, for responses a mock server
    /// won't send. Returns the server's base URL.
    fn serve_raw_once(response: &'static [u8]) -> String {
        use std::io::{Read, Write};

        let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        let address = listener.local_addr().unwrap();

        std::thread::spawn(move || {
            let (mut stream, _) = listener.accept().unwrap();
            let mut request = Vec::new();
            let mut buffer = [0; 1024];
            while !request.windows(4).any(|window| window == b"\r\n\r\n") {
                let read = stream.read(&mut buffer).unwrap();
                if read == 0 {
                    break;
                }
                request.extend_from_slice(&buffer[..read]);
            }
            stream.write_all(response).unwrap();
        });

        format!("http://{address}/")
    }

    #[tokio::test]
    async fn an_error_status_wins_over_a_body_that_cannot_be_read() {
        // The connection closes long before the promised 100 bytes of body arrive.
        let base_url = serve_raw_once(
            b"HTTP/1.1 503 Service Unavailable\r\nContent-Length: 100\r\nConnection: close\r\n\r\nshort",
        );
        let client = EnergyZero::builder().base_url(base_url).build().unwrap();

        let error = client.energy_prices(nov_13()).await.unwrap_err();

        assert!(
            matches!(&error, Error::Status { status, message: None, body }
                if status.as_u16() == 503 && body.is_empty()),
            "{error:?}"
        );
    }

    #[tokio::test]
    async fn requests_never_leave_the_base_url() {
        let server = MockServer::start().await;
        Mock::given(any())
            .respond_with(ResponseTemplate::new(200).set_body_json(json!({})))
            .expect(0)
            .mount(&server)
            .await;
        let client = EnergyZero::builder()
            .base_url(format!("{}/public/v1/", server.uri()))
            .build()
            .unwrap();

        let elsewhere = format!("{}/admin", server.uri());
        for path in [
            "../admin",
            "v1/../../../admin",
            "%2E%2E/admin",
            elsewhere.as_str(),
        ] {
            let error = client
                .request::<Value, _>(path, &[("date", "02-12-2026")])
                .await
                .unwrap_err();

            assert!(
                matches!(&error, Error::InvalidUrl { url, .. } if url == path),
                "{path}: {error:?}"
            );
            assert!(error.is_invalid_input());
        }
    }

    #[tokio::test]
    async fn sends_the_crate_user_agent_and_the_php_packages_accept_header() {
        let server = fake_api(vec![(
            "13-11-2026",
            hourly_response("2026-11-12T23:00:00Z", 24),
        )])
        .await;

        client(&server).energy_prices(nov_13()).await.unwrap();

        let requests = server.received_requests().await.unwrap();
        assert_eq!(requests[0].headers["user-agent"], DEFAULT_USER_AGENT);
        assert_eq!(
            requests[0].headers["accept"],
            "application/json, text/plain"
        );
    }

    #[tokio::test]
    async fn slow_responses_time_out() {
        let server = fake_api(vec![(
            "13-11-2026",
            hourly_response("2026-11-12T23:00:00Z", 24).set_delay(Duration::from_secs(5)),
        )])
        .await;
        let client = builder(&server)
            .timeout(Duration::from_millis(100))
            .build()
            .unwrap();

        match client.energy_prices(nov_13()).await.unwrap_err() {
            Error::Http(error) => assert!(error.is_timeout(), "{error:?}"),
            other => panic!("expected a timeout, got {other:?}"),
        }
    }

    #[tokio::test]
    async fn a_custom_http_client_is_used() {
        let server = MockServer::start().await;
        Mock::given(method("GET"))
            .and(path("/prices"))
            .and(wiremock::matchers::header("x-custom", "yes"))
            .respond_with(hourly_response("2026-11-12T23:00:00Z", 24))
            .expect(1)
            .mount(&server)
            .await;

        let mut headers = HeaderMap::new();
        headers.insert("x-custom", HeaderValue::from_static("yes"));
        let http = energyzero::reqwest::Client::builder()
            .default_headers(headers)
            .build()
            .unwrap();

        builder(&server)
            .http_client(http)
            .build()
            .unwrap()
            .energy_prices(nov_13())
            .await
            .unwrap();
    }
}
