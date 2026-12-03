use crate::{app::*, audio, manager, security};
use des::{
    cipher::{generic_array::GenericArray, BlockDecrypt, KeyInit},
    Des,
};
use serde::{Deserialize, Serialize};
use std::fs;
use zeroize::Zeroize;
pub const DEFAULT_PASSWORD: &str = "????";
pub fn stored_password(config: &serde_json::Value) -> Result<String, String> {
    if let Some(password) = config["Password"].as_str().filter(|s| !s.is_empty()) {
        password_hex(password)?;
        return Ok(password.into());
    }
    // Migrate earlier packages without changing an already configured password.
    if let Some(encoded) = config["PasswordHex"].as_str().filter(|s| !s.is_empty()) {
        let bytes = security::unhex(encoded)?;
        if bytes.len() != 9 {
            return Err("Invalid legacy VNC password".into());
        }
        let key =
            Des::new_from_slice(&[23u8, 82, 107, 6, 35, 78, 88, 7].map(u8::reverse_bits)).unwrap();
        let mut block = GenericArray::clone_from_slice(&bytes[..8]);
        key.decrypt_block(&mut block);
        let length = block.iter().position(|b| *b == 0).unwrap_or(8);
        let password = String::from_utf8(block[..length].to_vec()).map_err(|e| e.to_string())?;
        password_hex(&password)?;
        return Ok(password);
    }
    Ok(DEFAULT_PASSWORD.into())
}
fn save_plain_password(spec: &mut AppSpec, password: &str) -> Result<(), String> {
    let value = if password.is_empty() {
        stored_password(&spec.config)?
    } else {
        password_hex(password)?;
        password.into()
    };
    spec.config["Password"] = serde_json::json!(value);
    if let Some(config) = spec.config.as_object_mut() {
        config.remove("PasswordHex");
        config.remove("AudioToken");
    }
    Ok(())
}
#[derive(Serialize, Deserialize)]
pub struct Settings {
    pub vnc_port: u16,
    pub audio_port: u16,
    pub audio_enabled: bool,
    pub password: String,
    #[serde(default = "release_ports_by_default")]
    pub release_conflicting_ports: bool,
}
fn release_ports_by_default() -> bool {
    true
}
impl Drop for Settings {
    fn drop(&mut self) {
        self.password.zeroize();
    }
}
pub fn core(spec: &AppSpec) -> AppSpec {
    let mut core = spec.clone();
    core.role = "D".into();
    core.name = if spec.custom_name {
        format!("{}Desktop", spec.name)
    } else {
        "VncServerDesktop".into()
    };
    core.title = "VNC Server Desktop".into();
    core.exe = spec.dir.join("Core/winvnc.exe");
    core
}
pub use crate::security::vnc_password_hex as password_hex;
pub fn make_request(spec: &AppSpec, settings: &Settings) -> Result<String, String> {
    let id = security::random_key()[..32].to_owned();
    let plain = zeroize::Zeroizing::new(serde_json::to_vec(settings).map_err(|e| e.to_string())?);
    let protected = security::protect(&plain, true)?;
    security::write_private(
        &spec.dir.join(format!("Data/Requests/{id}.dat")),
        &protected,
    )?;
    Ok(id)
}
pub fn apply_request(spec: &mut AppSpec, id: &str) -> Result<bool, String> {
    if id.len() != 32 || !id.bytes().all(|c| c.is_ascii_hexdigit()) {
        return Err("Invalid settings request".into());
    }
    let path = spec.dir.join(format!("Data/Requests/{id}.dat"));
    let encrypted = fs::read(&path).map_err(|e| e.to_string())?;
    let plain = zeroize::Zeroizing::new(security::unprotect(&encrypted)?);
    let settings: Settings = serde_json::from_slice(&plain).map_err(|e| e.to_string())?;
    if settings.vnc_port == 0
        || settings.audio_port == 0
        || settings.vnc_port == settings.audio_port
    {
        return Err("VNC and audio ports must be distinct valid ports".into());
    }
    for entry in [manager::inspect(spec)?, manager::inspect(&core(spec))?] {
        if entry.installed && entry.state != windows_sys::Win32::System::Services::SERVICE_STOPPED {
            return Err("Stop the Server before changing settings".into());
        }
    }
    spec.config = read_json(&spec.dir.join("config.json"))?;
    save_plain_password(spec, &settings.password)?;
    spec.config["VncPort"] = serde_json::json!(settings.vnc_port);
    spec.config["AudioPort"] = serde_json::json!(settings.audio_port);
    spec.config["AudioEnabled"] = serde_json::json!(settings.audio_enabled);
    if let Some(config) = spec.config.as_object_mut() {
        config.remove("AudioToken");
    }
    prepare_core_port(spec)?;
    fs::write(
        spec.dir.join("config.json"),
        serde_json::to_vec_pretty(&spec.config).unwrap(),
    )
    .map_err(|e| e.to_string())?;
    write_ini(spec)?;
    audio::ensure_certificate(spec)?;
    let _ = fs::remove_file(path);
    Ok(settings.release_conflicting_ports)
}
pub fn write_ini(spec: &AppSpec) -> Result<(), String> {
    let name = core(spec).name;
    let port = spec.port("CorePort", 5902)?;
    let pass = password_hex(&stored_password(&spec.config)?)?;
    let language = crate::language::t("zhtw", "en");
    let ini=format!("[admin]\r\nUseRegistry=0\r\nLanguage={language}\r\nAuthRequired=1\r\nUseDSMPlugin=0\r\nSecure=0\r\nSocketConnect=1\r\nHTTPConnect=0\r\nAutoPortSelect=0\r\nPortNumber={port}\r\nDisableTrayIcon=1\r\nRemoveWallpaper=0\r\nAllowLoopback=1\r\nLoopbackOnly=1\r\nInputsEnabled=1\r\nFileTransferEnabled=1\r\nFTUserImpersonation=1\r\nQuerySetting=2\r\nDebugMode=0\r\nUseIpv6=0\r\n[ultravnc]\r\npasswd={pass}\r\n");
    fs::create_dir_all(spec.dir.join("Core")).map_err(|e| e.to_string())?;
    for file in ["ultravnc.ini".to_owned(), format!("{name}.ini")] {
        fs::write(spec.dir.join("Core").join(file), &ini).map_err(|e| e.to_string())?;
    }
    fs::write(spec.dir.join("Core/ultravnc.portable"), b"").map_err(|e| e.to_string())?;
    Ok(())
}
pub fn perform(
    spec: &AppSpec,
    action: &str,
    release_conflicting_ports: bool,
) -> Result<String, String> {
    let desktop = core(spec);
    match action {
        "start" => {
            spec.validate_files()?;
            if release_conflicting_ports && !crate::privilege::is_elevated() {
                return Err("釋放被占用的通訊埠需要系統管理員權限。".into());
            }
            let mut current = spec.clone();
            save_plain_password(&mut current, "")?;
            if manager::inspect(&desktop)?.state
                != windows_sys::Win32::System::Services::SERVICE_RUNNING
            {
                prepare_core_port(&mut current)?;
                fs::write(
                    current.dir.join("config.json"),
                    serde_json::to_vec_pretty(&current.config).unwrap(),
                )
                .map_err(|e| e.to_string())?;
            }
            let spec = &current;
            let desktop_state = manager::inspect(&desktop)?;
            let server_state = manager::inspect(spec)?;
            use windows_sys::Win32::System::Services::SERVICE_RUNNING;
            let was_running = desktop_state.state == SERVICE_RUNNING;
            write_ini(spec)?;
            audio::ensure_certificate(spec)?;
            if server_state.state != SERVICE_RUNNING {
                let mut endpoints = vec![(
                    spec.config["VncListen"].as_str().unwrap_or("0.0.0.0"),
                    spec.port("VncPort", 5900)?,
                )];
                if spec.config["AudioEnabled"].as_bool().unwrap_or(true) {
                    let audio_port = spec.port("AudioPort", 5910)?;
                    if audio_port == endpoints[0].1 {
                        return Err("VNC 與音訊通訊埠必須不同。".into());
                    }
                    endpoints.push((
                        spec.config["AudioListen"].as_str().unwrap_or("0.0.0.0"),
                        audio_port,
                    ));
                }
                crate::port_takeover::ensure_available(
                    spec,
                    &endpoints,
                    release_conflicting_ports,
                    &[desktop_state.pid, server_state.pid],
                )?;
            }
            manager::perform(&desktop, "start")?;
            if let Err(error) = wait_for_desktop(spec) {
                if !was_running {
                    let _ = manager::perform(&desktop, "stop");
                }
                return Err(error);
            }
            if let Err(error) = manager::perform(spec, "start") {
                if !was_running {
                    let _ = manager::perform(&desktop, "stop");
                }
                return Err(error);
            }
            Ok("VNC Server started; services use automatic startup".into())
        }
        "stop" | "delete" => {
            let audio = manager::perform(spec, action);
            let video = manager::perform(&desktop, action);
            audio?;
            video?;
            if action == "delete" {
                crate::tray_bootstrap::unregister(spec)?;
            }
            Ok(format!("VNC Server {action} completed"))
        }
        _ => Err("Unknown Server action".into()),
    }
}
fn wait_for_desktop(spec: &AppSpec) -> Result<(), String> {
    use std::{
        io::Read,
        net::{SocketAddr, TcpStream},
        time::{Duration, Instant},
    };
    let address = SocketAddr::from(([127, 0, 0, 1], spec.port("CorePort", 5902)?));
    let deadline = Instant::now() + Duration::from_secs(20);
    while Instant::now() < deadline {
        if let Ok(mut stream) = TcpStream::connect_timeout(&address, Duration::from_millis(300)) {
            stream.set_read_timeout(Some(Duration::from_secs(1))).ok();
            let mut greeting = [0; 12];
            if stream.read_exact(&mut greeting).is_ok() && greeting.starts_with(b"RFB ") {
                return Ok(());
            }
        }
        std::thread::sleep(Duration::from_millis(200));
    }
    Err(
        "Desktop service started but the VNC listener did not become ready; check the service log"
            .into(),
    )
}
fn prepare_core_port(spec: &mut AppSpec) -> Result<(), String> {
    let public = spec.port("VncPort", 5900)?;
    let audio = spec.port("AudioPort", 5910)?;
    if let Some(existing) = spec.config["CorePort"]
        .as_u64()
        .and_then(|v| u16::try_from(v).ok())
    {
        if existing != 0
            && existing != public
            && existing != audio
            && std::net::TcpListener::bind(("127.0.0.1", existing)).is_ok()
        {
            return Ok(());
        }
    }
    loop {
        let listener = std::net::TcpListener::bind(("127.0.0.1", 0)).map_err(|e| e.to_string())?;
        let port = listener.local_addr().map_err(|e| e.to_string())?.port();
        if port != public && port != audio {
            spec.config["CorePort"] = serde_json::json!(port);
            return Ok(());
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn plain_password_default_and_legacy_migration() {
        assert_eq!(stored_password(&serde_json::json!({})).unwrap(), "????");
        assert_eq!(
            stored_password(&serde_json::json!({"Password":"plain123","PasswordHex":"invalid"}))
                .unwrap(),
            "plain123"
        );
        assert_eq!(
            stored_password(&serde_json::json!({"PasswordHex":"5b2e449b062d6e8800"})).unwrap(),
            "Test1234"
        );
        assert!(stored_password(&serde_json::json!({"Password":"123456789"})).is_err());
    }
    #[test]
    fn legacy_password_matches_official_d3des_vector() {
        // The native engine accepted this stored value during the RFB integration test.
        assert_eq!(password_hex("Test1234").unwrap(), "5b2e449b062d6e8800");
        for bad in ["", "123456789", "密碼", "abc\n"] {
            assert!(password_hex(bad).is_err());
        }
    }
}
