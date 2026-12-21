// SPDX-License-Identifier: LicenseRef-MITNC-1.0
// Copyright (c) 2026 James Ng

#![cfg_attr(
    all(target_os = "windows", not(test)),
    windows_subsystem = "windows"
)]

pub mod state;

#[cfg(target_os = "windows")]
mod native_player;
#[cfg(target_os = "windows")]
mod win32_media;
#[cfg(target_os = "windows")]
mod win32_net;
#[cfg(target_os = "windows")]
mod win32_ui;

fn main() {
    let args: Vec<String> = std::env::args().collect();
    if args.iter().any(|a| a == "--mcp-stdio") {
        let port = args
            .windows(2)
            .find(|w| w[0] == "--mcp-port")
            .and_then(|w| w[1].parse::<u16>().ok())
            .unwrap_or(ferrite_core::MCP_DEFAULT_PORT);
        std::process::exit(ferrite_core::run_stdio_proxy("127.0.0.1", port));
    }

    #[cfg(target_os = "windows")]
    {
        if let Err(err) = win32_ui::run_windows_app() {
            eprintln!("Ferrite Windows error: {}", err);
            std::process::exit(1);
        }
    }

    #[cfg(not(target_os = "windows"))]
    {
        println!(
            "ferrite-windows targets Windows 10/11 (Win32 + D3D11/Media Foundation). Use `ferrite-linux` on Linux."
        );
    }
}
