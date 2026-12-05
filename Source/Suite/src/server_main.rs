#![windows_subsystem = "windows"]
#![allow(dead_code)]
#[cfg(not(target_feature = "crt-static"))]
compile_error!("Build from Suite directory to enable portable static CRT");
mod app;
mod config_file;
// The Server never opens authenticated AD Gateway client connections.
mod ad_access {
    pub fn connect(
        _: std::net::TcpStream,
        _: &crate::book::Entry,
        _: u16,
    ) -> Result<std::net::TcpStream, String> {
        Err("AD Gateway is Viewer-only".into())
    }
}
mod audio;
mod book;
mod connection_notifications;
mod elevation;
mod installed;
mod l10n;
mod language;
mod logging;
mod manager;
mod manager_style;
mod native_ui;
mod port_takeover;
mod privilege;
mod rfb;
mod security;
mod server_addresses;
mod server_control;
mod server_tray;
mod server_ui;
mod service;
mod single_instance;
mod tickets;
mod tray_bootstrap;
mod wire;
use app::*;
fn default_config() -> Result<serde_json::Value, String> {
    let mut config: serde_json::Value = serde_json::from_str(include_str!(concat!(
        env!("OUT_DIR"),
        "/default-server.json"
    )))
    .map_err(|error| error.to_string())?;
    config["Password"] = security::random_key()[..8].into();
    Ok(config)
}
fn main() {
    let args = std::env::args().skip(1).collect::<Vec<_>>();
    let result = (|| -> Result<(), String> {
        let interactive = !args.iter().any(|arg| {
            matches!(
                arg.as_str(),
                "--service" | "--manage" | "--tray" | "--audio-fixture"
            )
        });
        if interactive && installed::elevate_if_needed(&args)? {
            return Ok(());
        }
        let initializer = interactive.then_some(default_config as config_file::InitialConfig);
        let mut spec = AppSpec::load(&args, initializer)?;
        crate::language::initialize(&spec.dir);
        if args.iter().any(|v| v == "--service") {
            return service::dispatch(spec);
        }
        if args.iter().any(|v| v == "--audio-fixture") {
            audio::ensure_certificate(&spec)?;
            let (tx, _rx) = std::sync::mpsc::channel();
            return rfb::suite(
                spec,
                std::sync::Arc::new(std::sync::atomic::AtomicBool::new(false)),
                true,
                tx,
                None,
            );
        }
        if let Some(i) = args.iter().position(|v| v == "--manage") {
            let action = args.get(i + 1).ok_or("Missing action")?;
            let outcome = if !privilege::is_elevated() {
                Err("Administrator privileges are required to manage the service".into())
            } else {
                (|| -> Result<String, String> {
                    let release_conflicting_ports =
                        if let Some(i) = args.iter().position(|v| v == "--request") {
                            if action != "start" {
                                return Err("Settings apply only to Start".into());
                            }
                            server_control::apply_request(
                                &mut spec,
                                args.get(i + 1).ok_or("Missing request")?,
                            )?
                        } else {
                            action == "start"
                        };
                    server_control::perform(&spec, action, release_conflicting_ports)
                })()
            };
            if let Some(i) = args.iter().position(|v| v == "--operation") {
                let id = args.get(i + 1).ok_or("Missing operation")?;
                if id.len() != 32 || !id.bytes().all(|c| c.is_ascii_hexdigit()) {
                    return Err("Invalid operation".into());
                }
                std::fs::create_dir_all(spec.dir.join("Logs/Operations"))
                    .map_err(|e| e.to_string())?;
                let reply = ActionResult {
                    ok: outcome.is_ok(),
                    message: outcome.clone().unwrap_or_else(|e| e),
                };
                std::fs::write(spec.operation_file(id), serde_json::to_vec(&reply).unwrap())
                    .map_err(|e| e.to_string())?;
            }
            return outcome.map(|_| ());
        }
        if args.iter().any(|v| v == "--tray") {
            return server_ui::run_tray(spec);
        }
        server_ui::run(spec)
    })();
    if let Err(error) = result {
        if args.is_empty() {
            native_ui::message("VNC Server", &error);
        }
        if let Ok(spec) = AppSpec::load(&args, None) {
            spec.log(&error);
        }
        std::process::exit(1);
    }
}
