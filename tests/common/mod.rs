//! Helpers shared by the integration tests.

// Each test crate uses a different subset of these helpers.
#![allow(dead_code)]

use std::path::Path;

use energyzero::EnergyZero;
use wiremock::matchers::{method, path};
use wiremock::{Mock, MockBuilder, MockServer, ResponseTemplate};

/// Reads a JSON fixture from `tests/fixtures`.
pub fn fixture(name: &str) -> String {
    let path = Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("tests/fixtures")
        .join(name);

    std::fs::read_to_string(&path)
        .unwrap_or_else(|error| panic!("can't read {}: {error}", path.display()))
}

/// A `200 OK` response with a fixture as its JSON body.
pub fn json_fixture(name: &str) -> ResponseTemplate {
    ResponseTemplate::new(200).set_body_raw(fixture(name), "application/json")
}

/// A mock for `GET /energyprices`, to refine with more matchers.
pub fn prices_endpoint() -> MockBuilder {
    Mock::given(method("GET")).and(path("/energyprices"))
}

/// A client that sends its requests to the mock server.
pub fn client(server: &MockServer) -> EnergyZero {
    EnergyZero::builder()
        .base_url(server.uri())
        .build()
        .expect("the client builds")
}
