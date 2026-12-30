use std::path::PathBuf;

use futures_util::SinkExt;
use tokio_tungstenite::{connect_async, tungstenite::Message};

pub async fn flash(address: &str, file: &PathBuf) -> Result<(), Box<dyn std::error::Error>> {
    let data = std::fs::read(file)?;
    println!("Firmware: {} ({} bytes)", file.display(), data.len());

    // 1. Find problems while the controller still works
    check_uf2(&data)?;
    let base_url = format!(
        "{}/flash",
        address.replace("ws://", "http://").trim_end_matches('/')
    );
    let client = reqwest::Client::builder()
        .timeout(std::time::Duration::from_secs(30))
        .build()?;
    let resp = client.get(&base_url).send().await?;
    if resp.status() == reqwest::StatusCode::METHOD_NOT_ALLOWED {
        println!("Bridge is too old to check whether flashing is possible, continuing.");
    } else if !resp.status().is_success() {
        return Err(format!(
            "bridge cannot flash, controller left unchanged: {}",
            resp.text().await?.trim()
        )
        .into());
    }

    // 2. Enter bootloader via PE system command
    println!("Entering bootloader...");
    let raw_address = format!("{}/raw", address.trim_end_matches('/'));
    let (mut ws, _) = connect_async(&raw_address).await?;
    let msg = midi_controller::property_exchange::build_set_inquiry(
        [0x10, 0x20, 0x30, 0x40],
        [0x01, 0x02, 0x03, 0x04],
        0x70,
        midi_controller::config::SYSTEM_COMMAND_RESOURCE,
        &[midi_controller::config::SystemCommand::Bootloader as u8],
    );
    ws.send(Message::Binary(msg.to_vec())).await?;
    drop(ws);

    // 3. Upload UF2 via HTTP POST to bridge /flash (bridge waits for drive internally)
    println!("Uploading firmware to bridge...");
    tokio::time::sleep(std::time::Duration::from_secs(4)).await;

    let form = reqwest::multipart::Form::new().part(
        "firmware",
        reqwest::multipart::Part::bytes(data).file_name("firmware.uf2"),
    );
    let result = match client.post(&base_url).multipart(form).send().await {
        Ok(resp) => {
            let status = resp.status();
            let body = resp.text().await.unwrap_or_default();
            if status.is_success() {
                Ok(body)
            } else {
                Err(format!("{status}: {}", body.trim()))
            }
        }
        Err(e) => Err(e.to_string()),
    };
    match result {
        Ok(body) => {
            println!("{}", body.trim());
            println!("Device will reboot. Bridge will auto-reconnect.");
            Ok(())
        }
        Err(e) => Err(format!(
            "flash failed: {e}. \
             The controller may still be in its bootloader: run this command again, \
             or power-cycle the pedalboard to start the old firmware."
        )
        .into()),
    }
}

/// Check that the file is a complete UF2 image for the RP2040.
fn check_uf2(data: &[u8]) -> Result<(), String> {
    const BLOCK: usize = 512;
    const RP2040_FAMILY: u32 = 0xe48b_ff56;
    let word = |block: &[u8], at: usize| u32::from_le_bytes(block[at..at + 4].try_into().unwrap());

    if data.is_empty() || !data.len().is_multiple_of(BLOCK) {
        return Err("not a complete UF2 file".into());
    }
    let blocks = data.len() / BLOCK;
    for (i, block) in data.chunks(BLOCK).enumerate() {
        if word(block, 0) != 0x0a32_4655
            || word(block, 4) != 0x9e5d_5157
            || word(block, 508) != 0x0ab1_6f30
        {
            return Err(format!("not a UF2 file (block {i})"));
        }
        if word(block, 28) != RP2040_FAMILY {
            return Err("UF2 file is not for the RP2040".into());
        }
        if word(block, 24) as usize != blocks {
            return Err("UF2 file is incomplete".into());
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn uf2(blocks: u32, family: u32) -> Vec<u8> {
        let mut data = Vec::new();
        for i in 0..blocks {
            let mut block = vec![0u8; 512];
            let words = [
                (0, 0x0a32_4655),
                (4, 0x9e5d_5157),
                (20, i),
                (24, blocks),
                (28, family),
                (508, 0x0ab1_6f30),
            ];
            for (at, value) in words {
                block[at..at + 4].copy_from_slice(&u32::to_le_bytes(value));
            }
            data.extend(block);
        }
        data
    }

    #[test]
    fn accepts_rp2040_image() {
        assert!(check_uf2(&uf2(3, 0xe48b_ff56)).is_ok());
    }

    #[test]
    fn rejects_unusable_files() {
        let good = uf2(3, 0xe48b_ff56);
        assert!(check_uf2(&[]).is_err());
        assert!(check_uf2(&[0u8; 512]).is_err());
        assert!(check_uf2(&good[..1000]).is_err(), "cut inside a block");
        assert!(check_uf2(&good[..1024]).is_err(), "missing block");
        assert!(check_uf2(&uf2(3, 0xe48b_ff59)).is_err(), "RP2350");
    }
}
