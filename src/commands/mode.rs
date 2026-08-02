pub async fn set_mode(address: &str, mode: &str) -> Result<(), Box<dyn std::error::Error>> {
    let http_addr = address
        .replace("ws://", "http://")
        .trim_end_matches('/')
        .to_string();
    let url = format!("{}/mode?set={}", http_addr, mode);
    let resp = reqwest::Client::new().post(&url).send().await?;
    let body = resp.text().await?;
    match body.trim() {
        "studio" => println!("Mode: studio (full stack — SSH, WiFi, MOD UI available)"),
        "gig" => {
            println!("Mode: gig (minimal runtime — audio only, non-essential services stopped)")
        }
        other => eprintln!("Unexpected response: {}", other),
    }
    Ok(())
}
