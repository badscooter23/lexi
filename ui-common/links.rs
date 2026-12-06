//! Opening a web link in your browser, never in the app's own window:
//! shared by the Studio and Lexi Code (each includes this file with
//! `#[path]`). Only `http(s)` links without spaces or control characters.

/// Open `url` with the system's browser.
pub fn open_url(url: &str) -> Result<(), String> {
    use std::process::Command;
    let ok = (url.starts_with("https://") || url.starts_with("http://"))
        && !url.chars().any(|c| c.is_whitespace() || c.is_control());
    if !ok {
        return Err("only http(s) links can be opened".into());
    }
    let status = if cfg!(target_os = "macos") {
        Command::new("open").arg(url).status()
    } else if cfg!(target_os = "windows") {
        Command::new("rundll32")
            .args(["url.dll,FileProtocolHandler", url])
            .status()
    } else {
        Command::new("xdg-open").arg(url).status()
    };
    status.map(|_| ()).map_err(|e| e.to_string())
}
