//! Integration tests against a mock HTTP server.
//!
//! The fixtures in `tests/fixtures` are the mock data of the original PHP package's tests,
//! converted to the API's real format, plus responses captured from the live API.

mod common;

use std::time::Duration;

use common::{client, fixture, json_fixture, prices_endpoint};
use energyzero::jiff::civil::date;
use energyzero::jiff::tz::TimeZone;
use energyzero::jiff::{SignedDuration, Timestamp};
use energyzero::reqwest::header::{HeaderMap, HeaderValue};
use energyzero::{EnergyPrices, EnergyType, EnergyZero, Error, Interval, Price, PriceQuery};
use serde_json::{Value, json};
use wiremock::matchers::{header, headers, method, path, query_param};
use wiremock::{Mock, MockServer, ResponseTemplate};

/// 1 and 2 May 2023, the period the PHP tests request.
fn may_first_and_second() -> PriceQuery {
    PriceQuery::new(date(2023, 5, 1), date(2023, 5, 2))
}

fn may_first() -> PriceQuery {
    PriceQuery::day(date(2023, 5, 1))
}

fn ts(text: &str) -> Timestamp {
    text.parse().unwrap()
}

fn amounts(prices: &[Price]) -> Vec<f64> {
    prices.iter().map(|price| price.price).collect()
}

#[tokio::test]
async fn can_make_a_raw_request() {
    let server = MockServer::start().await;
    Mock::given(method("GET"))
        .and(path("/test"))
        .and(query_param("foo", "bar"))
        .respond_with(ResponseTemplate::new(200).set_body_json(json!({"data": "test"})))
        .expect(1)
        .mount(&server)
        .await;

    let result: Value = client(&server)
        .request("test", &[("foo", "bar")])
        .await
        .unwrap();

    assert_eq!(result, json!({"data": "test"}));
}

#[tokio::test]
async fn failed_requests_return_the_status_and_body() {
    let server = MockServer::start().await;
    Mock::given(method("GET"))
        .respond_with(ResponseTemplate::new(500).set_body_string("Internal Server Error"))
        .mount(&server)
        .await;

    let error = client(&server)
        .request::<Value, _>("test", &[("a", "b")])
        .await
        .unwrap_err();

    match error {
        Error::Status { status, body } => {
            assert_eq!(status.as_u16(), 500);
            assert_eq!(body, "Internal Server Error");
        }
        other => panic!("expected a status error, got {other:?}"),
    }
}

/// Answers one connection with `response` and closes it, for responses a mock server won't
/// send. Returns the server's base URL.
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

    let error = client
        .request::<Value, _>("energyprices", &[("interval", "4")])
        .await
        .unwrap_err();

    match error {
        Error::Status { status, body } => {
            assert_eq!(status.as_u16(), 503);
            assert_eq!(body, "");
        }
        other => panic!("expected a status error, got {other:?}"),
    }
}

#[tokio::test]
async fn requests_never_leave_the_base_url() {
    let server = MockServer::start().await;
    Mock::given(wiremock::matchers::any())
        .respond_with(ResponseTemplate::new(200).set_body_json(json!({})))
        .expect(0)
        .mount(&server)
        .await;
    let client = EnergyZero::builder()
        .base_url(format!("{}/v1/", server.uri()))
        .build()
        .unwrap();

    let elsewhere = format!("{}/admin", server.uri());
    for path in [
        "../admin",
        "v1/../../admin",
        "%2E%2E/admin",
        elsewhere.as_str(),
    ] {
        let error = client
            .request::<Value, _>(path, &[("interval", "4")])
            .await
            .unwrap_err();

        assert!(
            matches!(&error, Error::InvalidUrl { url, .. } if url == path),
            "{path}: {error:?}"
        );
    }
}

#[tokio::test]
async fn can_get_energy_prices() {
    let server = MockServer::start().await;
    prices_endpoint()
        .and(query_param("fromDate", "2023-04-30T22:00:00.000Z"))
        .and(query_param("tillDate", "2023-05-02T21:59:59.999Z"))
        .and(query_param("interval", "4"))
        .and(query_param("usageType", "1"))
        .and(query_param("inclBtw", "true"))
        // `headers` splits the comma-separated `Accept` value the client sends.
        .and(headers("accept", vec!["application/json", "text/plain"]))
        .respond_with(json_fixture("hourly.json"))
        .expect(1)
        .mount(&server)
        .await;

    let prices = client(&server)
        .energy_prices(may_first_and_second())
        .await
        .unwrap();

    let expected: EnergyPrices = serde_json::from_str(&fixture("hourly.json")).unwrap();
    assert_eq!(prices, expected);
    assert_eq!(amounts(&prices.prices), [0.1, 0.2]);
    assert_eq!(prices.average, Some(0.15));
    assert_eq!(prices.interval, Some(Interval::Hour));
    assert_eq!(prices.from, Some(ts("2023-04-30T22:00:00Z")));
}

#[tokio::test]
async fn sends_the_crate_user_agent() {
    let server = MockServer::start().await;
    prices_endpoint()
        .and(header("user-agent", energyzero::DEFAULT_USER_AGENT))
        .respond_with(json_fixture("hourly.json"))
        .expect(1)
        .mount(&server)
        .await;

    client(&server).energy_prices(may_first()).await.unwrap();
}

#[tokio::test]
async fn can_get_energy_prices_with_an_interval() {
    let server = MockServer::start().await;
    prices_endpoint()
        .and(query_param("interval", "3"))
        .and(query_param("fromDate", "2023-04-30T22:00:00.000Z"))
        .and(query_param("tillDate", "2023-05-01T21:59:59.999Z"))
        .respond_with(json_fixture("quarter_hourly.json"))
        .expect(1)
        .mount(&server)
        .await;

    let prices = client(&server)
        .energy_prices(may_first().interval(Interval::Quarter))
        .await
        .unwrap();

    assert_eq!(prices.len(), 4);
    assert_eq!(prices.interval, Some(Interval::Quarter));
    assert_eq!(prices.prices[1].reading_date, ts("2023-05-01T00:15:00Z"));
}

#[tokio::test]
async fn can_set_a_default_interval() {
    let server = MockServer::start().await;
    prices_endpoint()
        .and(query_param("interval", "3"))
        .respond_with(json_fixture("quarter_hourly.json"))
        .expect(1)
        .mount(&server)
        .await;

    let client = EnergyZero::builder()
        .base_url(server.uri())
        .default_interval(Interval::Quarter)
        .build()
        .unwrap();

    assert_eq!(client.energy_prices(may_first()).await.unwrap().len(), 4);
}

#[tokio::test]
async fn can_set_a_default_energy_type() {
    let server = MockServer::start().await;
    prices_endpoint()
        .and(query_param("usageType", "3"))
        .respond_with(json_fixture("gas.json"))
        .expect(1)
        .mount(&server)
        .await;

    let client = EnergyZero::builder()
        .base_url(server.uri())
        .default_energy_type(EnergyType::Gas)
        .build()
        .unwrap();

    let prices = client.energy_prices(may_first()).await.unwrap();
    assert_eq!(prices.prices[0].price, 0.8);
}

#[tokio::test]
async fn can_get_gas_prices() {
    let server = MockServer::start().await;
    prices_endpoint()
        .and(query_param("usageType", "3"))
        .and(query_param("interval", "4"))
        .respond_with(json_fixture("gas.json"))
        .expect(1)
        .mount(&server)
        .await;

    let prices = client(&server)
        .gas_prices(may_first_and_second())
        .await
        .unwrap();

    assert_eq!(amounts(&prices.prices), [0.8, 0.85]);
    assert_eq!(prices.average, Some(0.825));
}

#[tokio::test]
async fn can_exclude_vat_per_query_or_by_default() {
    let server = MockServer::start().await;
    prices_endpoint()
        .and(query_param("inclBtw", "false"))
        .respond_with(json_fixture("day_gas_excl_vat.json"))
        .expect(2)
        .mount(&server)
        .await;

    let prices = client(&server)
        .energy_prices(may_first().vat(false))
        .await
        .unwrap();
    assert_eq!(prices.len(), 24);

    let without_vat = EnergyZero::builder()
        .base_url(server.uri())
        .default_vat(false)
        .build()
        .unwrap();
    without_vat.energy_prices(may_first()).await.unwrap();
}

#[tokio::test]
async fn can_get_the_current_price() {
    let now = Timestamp::now();
    let hour = floor_to_hour(now);
    let previous = hour - SignedDuration::from_hours(1);
    let next = hour + SignedDuration::from_hours(1);
    let end = next + SignedDuration::from_hours(1) - SignedDuration::from_millis(1);

    let server = MockServer::start().await;
    prices_endpoint()
        .respond_with(ResponseTemplate::new(200).set_body_json(json!({
            "Prices": [
                {"readingDate": previous.to_string(), "price": 0.1},
                {"readingDate": hour.to_string(), "price": 0.15},
                {"readingDate": next.to_string(), "price": 0.2},
            ],
            "intervalType": 4,
            "fromDate": previous.to_string(),
            "tillDate": end.to_string(),
            "average": 0.15,
        })))
        .expect(1)
        .mount(&server)
        .await;

    let price = client(&server)
        .current_price(PriceQuery::today())
        .await
        .unwrap();

    // The hour may have turned while the request was in flight.
    if floor_to_hour(Timestamp::now()) == hour {
        assert_eq!(price, Price::new(hour, 0.15));
    } else {
        assert_eq!(price, Price::new(next, 0.2));
    }
}

#[tokio::test]
async fn the_current_price_is_missing_outside_the_returned_period() {
    let server = MockServer::start().await;
    prices_endpoint()
        .respond_with(json_fixture("hourly.json"))
        .mount(&server)
        .await;

    let error = client(&server)
        .current_price(PriceQuery::today())
        .await
        .unwrap_err();

    assert!(matches!(error, Error::PriceNotFound { .. }), "{error:?}");
}

#[tokio::test]
async fn can_get_prices_for_specific_hours() {
    let server = MockServer::start().await;
    prices_endpoint()
        .and(query_param("fromDate", "2023-04-30T22:00:00.000Z"))
        .and(query_param("tillDate", "2023-05-01T21:59:59.999Z"))
        .respond_with(json_fixture("hours.json"))
        .expect(1)
        .mount(&server)
        .await;

    // 08:00 and 10:00 in Amsterdam are 06:00 and 08:00 UTC during summer time.
    let prices = client(&server)
        .prices_for_hours(may_first(), &[8, 10])
        .await
        .unwrap();

    assert_eq!(prices.len(), 2);
    assert_eq!(prices[0], Price::new(ts("2023-05-01T06:00:00Z"), 0.1));
    assert_eq!(prices[1], Price::new(ts("2023-05-01T08:00:00Z"), 0.15));
}

#[tokio::test]
async fn can_get_the_average_price_for_a_period() {
    let server = MockServer::start().await;
    prices_endpoint()
        .and(query_param("interval", "4"))
        .respond_with(json_fixture("hourly.json"))
        .expect(1)
        .mount(&server)
        .await;

    let average = client(&server)
        .average_price(may_first_and_second())
        .await
        .unwrap();

    assert_eq!(average, 0.15);
}

#[tokio::test]
async fn can_get_the_average_price_for_a_period_with_an_interval() {
    let server = MockServer::start().await;
    prices_endpoint()
        .and(query_param("interval", "3"))
        .respond_with(json_fixture("quarter_hourly.json"))
        .expect(1)
        .mount(&server)
        .await;

    let average = client(&server)
        .average_price(may_first().interval(Interval::Quarter))
        .await
        .unwrap();

    assert_eq!(average, 0.115);
}

#[tokio::test]
async fn the_average_falls_back_to_the_mean() {
    let server = MockServer::start().await;
    prices_endpoint()
        .respond_with(ResponseTemplate::new(200).set_body_json(json!({
            "Prices": [
                {"readingDate": "2023-05-01T00:00:00Z", "price": 0.1},
                {"readingDate": "2023-05-01T01:00:00Z", "price": 0.3},
            ],
        })))
        .mount(&server)
        .await;

    let average = client(&server).average_price(may_first()).await.unwrap();

    assert!((average - 0.2).abs() < 1e-12, "{average}");
}

#[tokio::test]
async fn can_get_the_lowest_price_for_a_period() {
    let server = MockServer::start().await;
    prices_endpoint()
        .respond_with(json_fixture("hourly.json"))
        .expect(1)
        .mount(&server)
        .await;

    let lowest = client(&server)
        .lowest_price(may_first_and_second())
        .await
        .unwrap();

    assert_eq!(lowest, Price::new(ts("2023-05-01T00:00:00Z"), 0.1));
}

#[tokio::test]
async fn can_get_the_lowest_price_for_a_period_with_an_interval() {
    let server = MockServer::start().await;
    prices_endpoint()
        .and(query_param("interval", "3"))
        .respond_with(json_fixture("quarter_hourly.json"))
        .expect(1)
        .mount(&server)
        .await;

    let lowest = client(&server)
        .lowest_price(may_first().interval(Interval::Quarter))
        .await
        .unwrap();

    assert_eq!(lowest, Price::new(ts("2023-05-01T00:00:00Z"), 0.1));
}

#[tokio::test]
async fn can_get_the_highest_price_for_a_period() {
    let server = MockServer::start().await;
    prices_endpoint()
        .respond_with(json_fixture("hourly.json"))
        .expect(1)
        .mount(&server)
        .await;

    let highest = client(&server)
        .highest_price(may_first_and_second())
        .await
        .unwrap();

    assert_eq!(highest, Price::new(ts("2023-05-01T01:00:00Z"), 0.2));
}

#[tokio::test]
async fn can_get_the_highest_price_for_a_period_with_an_interval() {
    let server = MockServer::start().await;
    prices_endpoint()
        .and(query_param("interval", "3"))
        .respond_with(json_fixture("quarter_hourly.json"))
        .expect(1)
        .mount(&server)
        .await;

    let highest = client(&server)
        .highest_price(may_first().interval(Interval::Quarter))
        .await
        .unwrap();

    assert_eq!(highest, Price::new(ts("2023-05-01T00:45:00Z"), 0.13));
}

#[tokio::test]
async fn can_get_prices_above_a_threshold() {
    let server = MockServer::start().await;
    prices_endpoint()
        .respond_with(json_fixture("thresholds.json"))
        .expect(1)
        .mount(&server)
        .await;

    let prices = client(&server)
        .prices_above(may_first_and_second(), 0.15)
        .await
        .unwrap();

    assert_eq!(
        prices,
        [
            Price::new(ts("2023-05-01T01:00:00Z"), 0.2),
            Price::new(ts("2023-05-01T02:00:00Z"), 0.3),
        ]
    );
}

#[tokio::test]
async fn can_get_prices_above_a_threshold_with_an_interval() {
    let server = MockServer::start().await;
    prices_endpoint()
        .and(query_param("interval", "3"))
        .respond_with(json_fixture("quarter_peaks.json"))
        .expect(1)
        .mount(&server)
        .await;

    let prices = client(&server)
        .prices_above(may_first().interval(Interval::Quarter), 0.25)
        .await
        .unwrap();

    assert_eq!(prices, [Price::new(ts("2023-05-01T00:15:00Z"), 0.3)]);
}

#[tokio::test]
async fn can_get_prices_below_a_threshold() {
    let server = MockServer::start().await;
    prices_endpoint()
        .respond_with(json_fixture("thresholds.json"))
        .expect(1)
        .mount(&server)
        .await;

    let prices = client(&server)
        .prices_below(may_first_and_second(), 0.25)
        .await
        .unwrap();

    assert_eq!(
        prices,
        [
            Price::new(ts("2023-05-01T00:00:00Z"), 0.1),
            Price::new(ts("2023-05-01T01:00:00Z"), 0.2),
        ]
    );
}

#[tokio::test]
async fn can_get_prices_below_a_threshold_with_an_interval() {
    let server = MockServer::start().await;
    prices_endpoint()
        .and(query_param("interval", "3"))
        .respond_with(json_fixture("quarter_peaks.json"))
        .expect(1)
        .mount(&server)
        .await;

    let prices = client(&server)
        .prices_below(may_first().interval(Interval::Quarter), 0.15)
        .await
        .unwrap();

    assert_eq!(prices, [Price::new(ts("2023-05-01T00:00:00Z"), 0.1)]);
}

#[tokio::test]
async fn can_get_peak_prices() {
    let server = MockServer::start().await;
    prices_endpoint()
        .respond_with(json_fixture("peaks.json"))
        .expect(1)
        .mount(&server)
        .await;

    let prices = client(&server)
        .peak_prices(may_first_and_second(), 2)
        .await
        .unwrap();

    assert_eq!(
        prices,
        [
            Price::new(ts("2023-05-01T01:00:00Z"), 0.3),
            Price::new(ts("2023-05-01T02:00:00Z"), 0.2),
        ]
    );
}

#[tokio::test]
async fn can_get_peak_prices_with_an_interval() {
    let server = MockServer::start().await;
    prices_endpoint()
        .and(query_param("interval", "3"))
        .respond_with(json_fixture("quarter_peaks.json"))
        .expect(1)
        .mount(&server)
        .await;

    let prices = client(&server)
        .peak_prices(may_first().interval(Interval::Quarter), 2)
        .await
        .unwrap();

    assert_eq!(
        prices,
        [
            Price::new(ts("2023-05-01T00:15:00Z"), 0.3),
            Price::new(ts("2023-05-01T00:30:00Z"), 0.2),
        ]
    );
}

#[tokio::test]
async fn can_get_valley_prices() {
    let server = MockServer::start().await;
    prices_endpoint()
        .respond_with(json_fixture("peaks.json"))
        .expect(1)
        .mount(&server)
        .await;

    let prices = client(&server)
        .valley_prices(may_first_and_second(), 2)
        .await
        .unwrap();

    assert_eq!(
        prices,
        [
            Price::new(ts("2023-05-01T00:00:00Z"), 0.1),
            Price::new(ts("2023-05-01T02:00:00Z"), 0.2),
        ]
    );
}

#[tokio::test]
async fn can_get_valley_prices_with_an_interval() {
    let server = MockServer::start().await;
    prices_endpoint()
        .and(query_param("interval", "3"))
        .respond_with(json_fixture("quarter_peaks.json"))
        .expect(1)
        .mount(&server)
        .await;

    let prices = client(&server)
        .valley_prices(may_first().interval(Interval::Quarter), 2)
        .await
        .unwrap();

    assert_eq!(
        prices,
        [
            Price::new(ts("2023-05-01T00:00:00Z"), 0.1),
            Price::new(ts("2023-05-01T00:30:00Z"), 0.2),
        ]
    );
}

#[tokio::test]
async fn an_empty_response_means_no_prices() {
    let server = MockServer::start().await;
    prices_endpoint()
        .respond_with(json_fixture("empty.json"))
        .expect(1)
        .mount(&server)
        .await;

    let error = client(&server)
        .energy_prices(PriceQuery::day(date(2030, 1, 15)))
        .await
        .unwrap_err();

    assert!(matches!(error, Error::NoPrices), "{error:?}");
    assert_eq!(error.to_string(), "no energy prices found for this period");
}

#[tokio::test]
async fn invalid_json_is_a_decode_error() {
    let server = MockServer::start().await;
    prices_endpoint()
        .respond_with(ResponseTemplate::new(200).set_body_string("<html>maintenance</html>"))
        .mount(&server)
        .await;

    let error = client(&server)
        .energy_prices(may_first())
        .await
        .unwrap_err();

    match error {
        Error::Decode { body, .. } => assert_eq!(body, "<html>maintenance</html>"),
        other => panic!("expected a decode error, got {other:?}"),
    }
}

#[tokio::test]
async fn slow_responses_time_out() {
    let server = MockServer::start().await;
    prices_endpoint()
        .respond_with(json_fixture("hourly.json").set_delay(Duration::from_secs(5)))
        .mount(&server)
        .await;

    let client = EnergyZero::builder()
        .base_url(server.uri())
        .timeout(Duration::from_millis(100))
        .build()
        .unwrap();

    match client.energy_prices(may_first()).await.unwrap_err() {
        Error::Http(error) => assert!(error.is_timeout(), "{error:?}"),
        other => panic!("expected a timeout, got {other:?}"),
    }
}

#[tokio::test]
async fn quarter_hour_gas_prices_send_no_request() {
    let server = MockServer::start().await;
    prices_endpoint()
        .respond_with(json_fixture("empty.json"))
        .expect(0)
        .mount(&server)
        .await;

    let error = client(&server)
        .gas_prices(PriceQuery::today().interval(Interval::Quarter))
        .await
        .unwrap_err();

    assert!(
        matches!(
            error,
            Error::UnsupportedInterval {
                interval: Interval::Quarter,
                energy_type: EnergyType::Gas,
            }
        ),
        "{error:?}"
    );
}

#[tokio::test]
async fn a_reversed_date_range_sends_no_request() {
    let server = MockServer::start().await;
    prices_endpoint()
        .respond_with(json_fixture("hourly.json"))
        .expect(0)
        .mount(&server)
        .await;

    let error = client(&server)
        .energy_prices(PriceQuery::new(date(2023, 5, 2), date(2023, 5, 1)))
        .await
        .unwrap_err();

    assert!(matches!(
        error,
        Error::InvalidDateRange { start, end }
            if start == date(2023, 5, 2) && end == date(2023, 5, 1)
    ));
}

#[tokio::test]
async fn a_base_url_with_a_path_prefix_is_respected() {
    let server = MockServer::start().await;
    Mock::given(method("GET"))
        .and(path("/v1/energyprices"))
        .respond_with(json_fixture("hourly.json"))
        .expect(1)
        .mount(&server)
        .await;

    let client = EnergyZero::builder()
        .base_url(format!("{}/v1", server.uri()))
        .build()
        .unwrap();

    client.energy_prices(may_first()).await.unwrap();
}

#[tokio::test]
async fn a_custom_http_client_is_used() {
    let server = MockServer::start().await;
    prices_endpoint()
        .and(header("x-custom", "yes"))
        .respond_with(json_fixture("hourly.json"))
        .expect(1)
        .mount(&server)
        .await;

    let mut headers = HeaderMap::new();
    headers.insert("x-custom", HeaderValue::from_static("yes"));
    let http = energyzero::reqwest::Client::builder()
        .default_headers(headers)
        .build()
        .unwrap();

    let client = EnergyZero::builder()
        .base_url(server.uri())
        .http_client(http)
        .build()
        .unwrap();

    client.energy_prices(may_first()).await.unwrap();
}

#[tokio::test]
async fn a_real_response_decodes() {
    let server = MockServer::start().await;
    prices_endpoint()
        .and(query_param("fromDate", "2026-11-29T23:00:00.000Z"))
        .and(query_param("tillDate", "2026-11-30T22:59:59.999Z"))
        .respond_with(json_fixture("day_electricity.json"))
        .expect(1)
        .mount(&server)
        .await;

    let prices = client(&server)
        .energy_prices(PriceQuery::day(date(2026, 11, 30)))
        .await
        .unwrap();

    assert_eq!(prices.len(), 24);
    assert_eq!(prices.average, Some(0.26));
    assert_eq!(prices.interval, Some(Interval::Hour));
    assert_eq!(prices.till, Some(ts("2026-11-30T22:59:59.999Z")));

    // The cheapest hour is 23:00 in Amsterdam, the most expensive 09:00.
    let amsterdam = TimeZone::get("Europe/Amsterdam").unwrap();
    let lowest = prices.lowest().unwrap();
    assert_eq!(lowest.price, 0.21);
    assert_eq!(lowest.reading_date_in(&amsterdam).hour(), 23);
    let highest = prices.highest().unwrap();
    assert_eq!(highest.price, 0.34);
    assert_eq!(highest.reading_date_in(&amsterdam).hour(), 9);

    // Midnight in Amsterdam is the first price of the day.
    assert_eq!(prices.at_hours(&[0], &amsterdam), [prices.prices[0]]);
    assert_eq!(
        prices
            .price_at(ts("2026-11-30T12:30:00Z"))
            .map(|price| price.price),
        Some(0.24)
    );
}

#[tokio::test]
async fn timestamps_without_offsets_are_read_as_utc() {
    let server = MockServer::start().await;
    prices_endpoint()
        .respond_with(json_fixture("legacy_without_offsets.json"))
        .mount(&server)
        .await;

    let prices = client(&server).energy_prices(may_first()).await.unwrap();

    assert_eq!(prices.prices[1].reading_date, ts("2023-05-01T01:00:00Z"));
}

fn floor_to_hour(instant: Timestamp) -> Timestamp {
    let second = instant.as_second();

    Timestamp::from_second(second - second.rem_euclid(3600)).unwrap()
}
