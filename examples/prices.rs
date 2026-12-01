//! Prints today's electricity prices in Amsterdam time, with the cheapest and most expensive
//! hours.
//!
//! ```shell
//! cargo run --example prices
//! ```

use energyzero::{EnergyZero, PriceQuery};

#[tokio::main]
async fn main() -> Result<(), Box<dyn std::error::Error>> {
    let client = EnergyZero::new()?;
    let prices = client.energy_prices(PriceQuery::today()).await?;
    let time_zone = client.time_zone();

    for price in &prices {
        let time = price.reading_date_in(time_zone);
        println!("{} €{:.2}/kWh", time.strftime("%H:%M"), price.price);
    }

    if let (Some(lowest), Some(highest)) = (prices.lowest(), prices.highest()) {
        println!(
            "\nCheapest at {}, most expensive at {}.",
            lowest.reading_date_in(time_zone).strftime("%H:%M"),
            highest.reading_date_in(time_zone).strftime("%H:%M"),
        );
    }

    if let Some(current) = prices.current() {
        println!("Right now: €{:.2}/kWh", current.price);
    }

    Ok(())
}
