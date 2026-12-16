#![cfg_attr(all(not(debug_assertions), windows), windows_subsystem = "windows")]

fn main() -> Result<(), Box<dyn std::error::Error>> {
    #[cfg(not(target_os = "android"))]
    loomagram_app::run()?;
    Ok(())
}
