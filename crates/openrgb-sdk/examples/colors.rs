//! Prints each device's active mode and its first few LED colors, as OpenRGB has them.
//! Usage: cargo run -p openrgb-sdk --example colors [address]

fn main() -> Result<(), Box<dyn std::error::Error>> {
    let addr = std::env::args().nth(1).unwrap_or_else(|| format!("127.0.0.1:{}", openrgb_sdk::DEFAULT_PORT));
    let mut client = openrgb_sdk::Client::connect(addr.as_str(), "Glowstarling colors probe")?;
    for c in client.controllers()? {
        let mode = c.modes.get(c.active_mode as usize).map_or("?", |m| m.name.as_str());
        let sample: Vec<String> =
            c.colors.iter().take(4).map(|x| format!("#{:02x}{:02x}{:02x}", x.r, x.g, x.b)).collect();
        println!("{:<40} mode {:<12} {}", c.name, mode, sample.join(" "));
    }
    Ok(())
}
