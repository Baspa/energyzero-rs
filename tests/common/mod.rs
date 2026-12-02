//! Helpers shared by the integration tests, modelled on the PHP package's `tests/Pest.php`.

#![allow(dead_code)]

use energyzero::jiff::{SignedDuration, Timestamp};
use energyzero::{EnergyZero, EnergyZeroBuilder};
use serde_json::{Value, json};
use wiremock::matchers::{method, path, query_param};
use wiremock::{Mock, MockServer, ResponseTemplate};

/// The contents of `tests/fixtures/{name}.json`.
pub fn fixture(name: &str) -> String {
    let path = format!("{}/tests/fixtures/{name}.json", env!("CARGO_MANIFEST_DIR"));

    std::fs::read_to_string(&path).unwrap_or_else(|error| panic!("{path}: {error}"))
}

/// A response the live API sent, from `tests/fixtures`.
pub fn recorded(name: &str) -> ResponseTemplate {
    ResponseTemplate::new(200).set_body_raw(fixture(name), "application/json")
}

/// A response body in the API's format with one slot of `minutes` per value from `first_start`,
/// the same in all four price lists.
pub fn prices_body(first_start: &str, values: &[f64], minutes: i64) -> Value {
    let first: Timestamp = first_start.parse().unwrap();
    let entries: Vec<Value> = (0..)
        .zip(values)
        .map(|(index, value)| {
            let start = first + SignedDuration::from_mins(index * minutes);
            let end = start + SignedDuration::from_mins(minutes);

            json!({
                "start": start.to_string(),
                "end": end.to_string(),
                "price": { "value": value.to_string() },
            })
        })
        .collect();

    json!({
        "interval": "RESPONSE_INTERVAL_HOUR",
        "range": {
            "start": entries.first().map(|entry| entry["start"].clone()),
            "end": entries.last().map(|entry| entry["end"].clone()),
        },
        "base": entries,
        "base_with_vat": entries,
        "all_in": entries,
        "all_in_with_vat": entries,
    })
}

/// A response with one slot of `minutes` per value from `first_start`.
pub fn prices_response(first_start: &str, values: &[f64], minutes: i64) -> ResponseTemplate {
    ResponseTemplate::new(200).set_body_json(prices_body(first_start, values, minutes))
}

/// A response with `hours` hourly slots from `first_start`, each priced 0.2 plus a hundredth
/// per hour of the day in UTC.
pub fn hourly_response(first_start: &str, hours: i64) -> ResponseTemplate {
    let first: Timestamp = first_start.parse().unwrap();
    let values: Vec<f64> = (0..hours)
        .map(|index| {
            let hour = (first + SignedDuration::from_hours(index))
                .to_zoned_datetime(energyzero::jiff::tz::TimeZone::UTC)
                .hour();

            (20.0 + f64::from(hour)).round() / 100.0
        })
        .collect();

    prices_response(first_start, &values, 60)
}

/// An error response in the API's format.
pub fn api_error(status: u16, code: i64, message: &str) -> ResponseTemplate {
    ResponseTemplate::new(status).set_body_json(json!({
        "code": code,
        "message": message,
        "details": [],
    }))
}

/// The API's answer for a date without prices.
pub fn no_prices() -> ResponseTemplate {
    api_error(404, 5, "prices do not span the whole requested date")
}

/// A mock API that answers `GET /prices` per `date` parameter. Any other request gets an empty
/// `404`, which the client reports as an error, so an unexpected request fails the test.
pub async fn fake_api(responses: Vec<(&str, ResponseTemplate)>) -> MockServer {
    let server = MockServer::start().await;

    for (date, response) in responses {
        Mock::given(method("GET"))
            .and(path("/prices"))
            .and(query_param("date", date))
            .respond_with(response)
            .mount(&server)
            .await;
    }

    server
}

/// A client builder that sends requests to `server`.
pub fn builder(server: &MockServer) -> EnergyZeroBuilder {
    EnergyZero::builder().base_url(server.uri())
}

/// A client that sends requests to `server`.
pub fn client(server: &MockServer) -> EnergyZero {
    builder(server).build().unwrap()
}

/// The query of each request `server` received, in order.
pub async fn sent_queries(server: &MockServer) -> Vec<Vec<(String, String)>> {
    server
        .received_requests()
        .await
        .unwrap_or_default()
        .iter()
        .map(|request| {
            request
                .url
                .query_pairs()
                .map(|(key, value)| (key.into_owned(), value.into_owned()))
                .collect()
        })
        .collect()
}

/// The query of the first request `server` received.
pub async fn sent_query(server: &MockServer) -> Vec<(String, String)> {
    sent_queries(server)
        .await
        .into_iter()
        .next()
        .expect("a request")
}

/// One parameter of the first request `server` received.
pub async fn sent_param(server: &MockServer, name: &str) -> String {
    sent_query(server)
        .await
        .into_iter()
        .find(|(key, _)| key == name)
        .map(|(_, value)| value)
        .unwrap_or_else(|| panic!("no `{name}` parameter"))
}

/// The `date` parameter of each request `server` received, in order.
pub async fn requested_dates(server: &MockServer) -> Vec<String> {
    sent_queries(server)
        .await
        .into_iter()
        .filter_map(|query| {
            query
                .into_iter()
                .find(|(key, _)| key == "date")
                .map(|(_, value)| value)
        })
        .collect()
}

/// The query parameters as owned pairs, for comparisons.
pub fn pairs(pairs: &[(&str, &str)]) -> Vec<(String, String)> {
    pairs
        .iter()
        .map(|(key, value)| ((*key).to_owned(), (*value).to_owned()))
        .collect()
}
