// SPDX-License-Identifier: LicenseRef-MITNC-1.0
// Copyright (c) 2026 James Ng

#[cfg(target_os = "linux")]
pub mod curl_net;
#[cfg(target_os = "linux")]
pub mod dl;
#[cfg(target_os = "linux")]
mod gst_common;
#[cfg(target_os = "linux")]
pub mod gst_media;
#[cfg(target_os = "linux")]
pub mod gtk_ui;

fn main() {
    let _ = (
        std::any::type_name::<ferrite_core::CatalogStore>(),
        std::any::type_name::<ferrite_media::TsMediaSession>(),
    );

    let args: Vec<String> = std::env::args().collect();
    if args.iter().any(|a| a == "--mcp-stdio") {
        let port = args
            .windows(2)
            .find(|w| w[0] == "--mcp-port")
            .and_then(|w| w[1].parse::<u16>().ok())
            .unwrap_or(ferrite_core::MCP_DEFAULT_PORT);
        std::process::exit(ferrite_core::run_stdio_proxy("127.0.0.1", port));
    }

    #[cfg(target_os = "linux")]
    {
        if args.iter().any(|a| a == "--check-runtime") {
            let curl_v = curl_net::CurlApi::get()
                .map(|c| c.version_string())
                .unwrap_or_else(|e| format!("ERR: {}", e));
            let gst_status = match gst_media::GstApi::get() {
                Ok(gst) => {
                    let (h264_dec, h264_hw) =
                        gst.select_best_video_decoder(ferrite_media::VideoCodec::H264);
                    let (hevc_dec, hevc_hw) =
                        gst.select_best_video_decoder(ferrite_media::VideoCodec::Hevc);
                    let (av1_dec, av1_hw) =
                        gst.select_best_video_decoder(ferrite_media::VideoCodec::Av1);
                    format!(
                        "OK (H.264={} [hw={}], HEVC={} [hw={}], AV1={} [hw={}])",
                        h264_dec, h264_hw, hevc_dec, hevc_hw, av1_dec, av1_hw
                    )
                }
                Err(e) => format!("ERR: {}", e),
            };
            let gtk_status = match gtk_ui::GtkApi::get() {
                Ok(_) => "OK (GTK 4 symbols bound)",
                Err(e) => &Box::leak(format!("ERR: {}", e).into_boxed_str()),
            };
            println!("Ferrite Linux Runtime Check:");
            println!("  libcurl   : {}", curl_v);
            println!("  GStreamer : {}", gst_status);
            println!("  GTK 4     : {}", gtk_status);
            return;
        }

        if let Err(err) = gtk_ui::run_linux_desktop_app() {
            eprintln!("Ferrite Linux error: {}", err);
            std::process::exit(1);
        }
    }

    #[cfg(not(target_os = "linux"))]
    {
        println!("ferrite-linux targets Linux desktops (GTK 4 + GStreamer VA-API).");
    }
}

#[cfg(all(test, target_os = "linux"))]
mod tests {
    use super::*;

    #[test]
    fn resolves_live_gtk4_gstreamer_and_libcurl_shared_libraries_and_frames_adts() {
        let strict_ci = std::env::var("CI")
            .map(|v| v == "true" || v == "1")
            .unwrap_or(false);

        let curl = curl_net::CurlApi::get().expect("load libcurl.so.4");
        assert!(curl.version_string().to_lowercase().contains("libcurl"));

        match gst_media::GstApi::get() {
            Ok(gst) => {
                let (dec_name, _) = gst.select_best_video_decoder(ferrite_media::VideoCodec::H264);
                assert!(!dec_name.is_empty());
                let (av1_name, _) = gst.select_best_video_decoder(ferrite_media::VideoCodec::Av1);
                assert!(!av1_name.is_empty());
            }
            Err(e) if !strict_ci && e.contains("cannot open shared object file") => {
                eprintln!("Skipping live GStreamer dlopen check in headless container: {}", e);
            }
            Err(e) => panic!("load libgstreamer-1.0.so.0 + libgstapp-1.0.so.0: {}", e),
        }

        match gtk_ui::GtkApi::get() {
            Ok(_gtk) => {}
            Err(e) if !strict_ci && e.contains("cannot open shared object file") => {
                eprintln!("Skipping live GTK 4 dlopen check in headless container: {}", e);
            }
            Err(e) => panic!("load libgtk-4.so.1 and resolve all GTK4 widgets: {}", e),
        }

        let adts = gst_media::wrap_raw_aac_in_adts(&[0x11, 0x90], &[0xDE, 0xAD, 0xBE, 0xEF]);
        assert_eq!(adts.len(), 11);
        assert_eq!(adts[0], 0xFF);
        assert_eq!(adts[1] & 0xF0, 0xF0);
    }
}
