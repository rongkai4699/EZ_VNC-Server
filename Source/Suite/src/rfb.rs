//! RFB security negotiation. Unmodified third-party clients retain the native
//! path. Our Viewer selects the private suite security type and carries normal
//! VNCAuth inside TLS; audio capability is returned only after VNCAuth succeeds.
use crate::{app::*, audio, book::Entry, security, tickets::Tickets, wire};
use serde::{Deserialize, Serialize};
use std::{
    io::{Read, Write},
    net::{Shutdown, TcpListener, TcpStream},
    sync::{
        atomic::{AtomicBool, AtomicUsize, Ordering},
        mpsc::{Sender, SyncSender},
        Arc,
    },
    time::Duration,
};
pub const SUITE_SECURITY: u8 = 249;
// UltraVNC uses a pseudo-authentication step to advertise file transfer/chat.
// It returns Continue, then asks for the actual password authentication.
const ULTRA_VNC: u8 = 17;
const VNC_AUTH: u8 = 2;
const AUTH_CONTINUE: [u8; 4] = [0xff; 4];
const SUITE_MAGIC: &[u8; 8] = b"VNSUITE2";
#[derive(Serialize, Deserialize, Default)]
struct Metadata {
    audio_port: Option<u16>,
    ticket: String,
}
#[derive(Clone)]
pub struct AudioSession {
    pub port: u16,
    pub ticket: String,
    pub pin: String,
}
pub struct Negotiated {
    pub pin: String,
    pub audio: Option<AudioSession>,
}
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ConnectionEvent {
    Connected,
    Disconnected,
}

// Only create a guard after the native engine has accepted the password.
struct Authenticated<'a>(Option<&'a SyncSender<ConnectionEvent>>);
impl<'a> Authenticated<'a> {
    fn new(events: Option<&'a SyncSender<ConnectionEvent>>) -> Self {
        Self(events.filter(|events| events.try_send(ConnectionEvent::Connected).is_ok()))
    }
}
impl Drop for Authenticated<'_> {
    fn drop(&mut self) {
        if let Some(events) = self.0 {
            let _ = events.try_send(ConnectionEvent::Disconnected);
        }
    }
}

fn types(stream: &mut impl Read) -> Result<Vec<u8>, String> {
    let mut count = [0];
    stream.read_exact(&mut count).map_err(|e| e.to_string())?;
    let mut values = vec![0; count[0] as usize];
    stream.read_exact(&mut values).map_err(|e| e.to_string())?;
    Ok(values)
}
fn send_types(stream: &mut impl Write, values: &[u8]) -> Result<(), String> {
    stream
        .write_all(&[values.len() as u8])
        .and_then(|_| stream.write_all(values))
        .and_then(|_| stream.flush())
        .map_err(|e| e.to_string())
}
pub fn serve(
    spec: AppSpec,
    stop: Arc<AtomicBool>,
    tickets: Arc<Tickets>,
    ready: Sender<Result<(), String>>,
    events: Option<SyncSender<ConnectionEvent>>,
) -> Result<(), String> {
    let setup = (|| -> Result<_, String> {
        let listener = TcpListener::bind((
            spec.config["VncListen"].as_str().unwrap_or("0.0.0.0"),
            spec.port("VncPort", 5900)?,
        ))
        .map_err(|e| e.to_string())?;
        listener.set_nonblocking(true).map_err(|e| e.to_string())?;
        Ok((listener, audio::server_config(&spec)?))
    })();
    let (listener, config) = match setup {
        Ok(v) => {
            let _ = ready.send(Ok(()));
            v
        }
        Err(e) => {
            let _ = ready.send(Err(e.clone()));
            return Err(e);
        }
    };
    let count = Arc::new(AtomicUsize::new(0));
    let mut workers: Vec<(std::thread::JoinHandle<()>, TcpStream)> = Vec::new();
    while !stop.load(Ordering::Relaxed) {
        match listener.accept() {
            Ok((socket, _)) => {
                wire::configure(&socket)?;
                if count.fetch_add(1, Ordering::SeqCst) >= 32 {
                    count.fetch_sub(1, Ordering::SeqCst);
                    continue;
                }
                let closer = socket.try_clone().map_err(|e| e.to_string())?;
                let (s, p, t, c, n) = (
                    stop.clone(),
                    spec.clone(),
                    tickets.clone(),
                    config.clone(),
                    count.clone(),
                );
                let events = events.clone();
                workers.push((
                    std::thread::spawn(move || {
                        if let Err(e) = server_peer(socket, &p, s, t, c, events.as_ref()) {
                            p.log(&format!("VNC transport closed: {e}"));
                        }
                        n.fetch_sub(1, Ordering::SeqCst);
                    }),
                    closer,
                ));
            }
            Err(e) if e.kind() == std::io::ErrorKind::WouldBlock => {
                std::thread::sleep(Duration::from_millis(20))
            }
            Err(e) => {
                stop.store(true, Ordering::SeqCst);
                spec.log(&e.to_string());
                break;
            }
        }
        workers.retain(|(worker, _)| !worker.is_finished());
    }
    for (_, socket) in &workers {
        let _ = socket.shutdown(Shutdown::Both);
    }
    for (worker, _) in workers {
        let _ = worker.join();
    }
    Ok(())
}
fn native_peer(
    mut client: TcpStream,
    mut core: TcpStream,
    mut selected: u8,
    stop: Arc<AtomicBool>,
    events: Option<&SyncSender<ConnectionEvent>>,
) -> Result<(), String> {
    if selected == ULTRA_VNC {
        let status = wire::transfer::<4>(&mut core, &mut client)?;
        if status != AUTH_CONTINUE {
            return wire::plain(client, core, stop);
        }
        let offered = types(&mut core)?;
        send_types(&mut client, &offered)?;
        if offered.is_empty() {
            return wire::plain(client, core, stop);
        }
        selected = wire::transfer::<1>(&mut client, &mut core)?[0];
    }
    let _session = if selected == VNC_AUTH {
        wire::transfer::<16>(&mut core, &mut client)?;
        wire::transfer::<16>(&mut client, &mut core)?;
        let result = wire::transfer::<4>(&mut core, &mut client)?;
        (result == [0; 4]).then(|| Authenticated::new(events))
    } else {
        None
    };
    wire::plain(client, core, stop)
}

fn server_peer(
    mut client: TcpStream,
    spec: &AppSpec,
    stop: Arc<AtomicBool>,
    tickets: Arc<Tickets>,
    config: Arc<rustls::ServerConfig>,
    events: Option<&SyncSender<ConnectionEvent>>,
) -> Result<(), String> {
    let mut core = TcpStream::connect(("127.0.0.1", spec.port("CorePort", 5902)?))
        .map_err(|e| e.to_string())?;
    wire::configure(&core)?;
    core.set_read_timeout(Some(Duration::from_secs(10))).ok();
    wire::transfer::<12>(&mut core, &mut client)?;
    let version = wire::transfer::<12>(&mut client, &mut core)?;
    match &version {
        b"RFB 003.003\n" => {
            let selected = u32::from_be_bytes(wire::transfer::<4>(&mut core, &mut client)?);
            if selected == u32::from(VNC_AUTH) {
                return native_peer(client, core, VNC_AUTH, stop, events);
            }
            return wire::plain(client, core, stop);
        }
        b"RFB 003.007\n" | b"RFB 003.008\n" => {}
        _ => return wire::plain(client, core, stop),
    }
    let native = types(&mut core)?;
    let mut offered = native.clone();
    if &version == b"RFB 003.008\n"
        && native.contains(&VNC_AUTH)
        && offered.len() < 255
        && !offered.contains(&SUITE_SECURITY)
    {
        offered.push(SUITE_SECURITY)
    }
    send_types(&mut client, &offered)?;
    if offered.is_empty() {
        return wire::plain(client, core, stop);
    }
    let mut selected = [0];
    client
        .read_exact(&mut selected)
        .map_err(|e| e.to_string())?;
    if selected[0] != SUITE_SECURITY {
        if !native.contains(&selected[0]) {
            return Err("Unsupported security type".into());
        }
        core.write_all(&selected).map_err(|e| e.to_string())?;
        return native_peer(client, core, selected[0], stop, events);
    }
    // Preserve the backend's UltraVNC identity when the suite terminates TLS.
    // Otherwise the backend never learns that its client supports extensions.
    if native.contains(&ULTRA_VNC) {
        core.write_all(&[ULTRA_VNC]).map_err(|e| e.to_string())?;
        let mut status = [0; 4];
        core.read_exact(&mut status).map_err(|e| e.to_string())?;
        if status != AUTH_CONTINUE {
            return Err("Invalid UltraVNC capability continuation".into());
        }
        if !types(&mut core)?.contains(&VNC_AUTH) {
            return Err("Native engine does not allow VNCAuth".into());
        }
    }
    client.set_read_timeout(Some(Duration::from_secs(10))).ok();
    let conn = rustls::ServerConnection::new(config).map_err(|e| e.to_string())?;
    let mut tls = rustls::StreamOwned::new(conn, client);
    while tls.conn.is_handshaking() {
        tls.conn
            .complete_io(&mut tls.sock)
            .map_err(|e| e.to_string())?;
    }
    tls.sock
        .set_read_timeout(Some(Duration::from_secs(120)))
        .ok();
    tls.write_all(SUITE_MAGIC).map_err(|e| e.to_string())?;
    core.write_all(&[VNC_AUTH]).map_err(|e| e.to_string())?;
    wire::transfer::<16>(&mut core, &mut tls)?;
    wire::transfer::<16>(&mut tls, &mut core)?;
    let result = wire::transfer::<4>(&mut core, &mut tls)?;
    if result != [0; 4] {
        return wire::tls(tls.conn.into(), tls.sock, core, stop);
    }
    let _session = Authenticated::new(events);
    let active = Arc::new(AtomicBool::new(true));
    let meta = if spec.config["AudioEnabled"].as_bool().unwrap_or(true) {
        Metadata {
            audio_port: Some(spec.port("AudioPort", 5910)?),
            ticket: tickets.issue(active.clone()),
        }
    } else {
        Metadata::default()
    };
    let outcome = (|| {
        let data = serde_json::to_vec(&meta).map_err(|e| e.to_string())?;
        tls.write_all(&(data.len() as u32).to_be_bytes())
            .and_then(|_| tls.write_all(&data))
            .and_then(|_| tls.flush())
            .map_err(|e| e.to_string())?;
        wire::tls(tls.conn.into(), tls.sock, core, stop)
    })();
    tickets.revoke(&active);
    outcome
}
// Accept exactly one local native Viewer. There is no audio checkbox or key:
// capability comes from the authenticated target's RFB negotiation.
pub fn bridge(
    local: TcpStream,
    entry: &Entry,
    stop: Arc<AtomicBool>,
    ready: Sender<Negotiated>,
) -> Result<(), String> {
    let remote = audio::connect(entry, entry.port)?;
    bridge_connected(local, remote, entry, stop, ready)
}
pub fn bridge_connected(
    mut local: TcpStream,
    mut remote: TcpStream,
    _entry: &Entry,
    stop: Arc<AtomicBool>,
    ready: Sender<Negotiated>,
) -> Result<(), String> {
    wire::configure(&local)?;
    wire::transfer::<12>(&mut remote, &mut local)?;
    let version = wire::transfer::<12>(&mut local, &mut remote)?;
    if &version != b"RFB 003.008\n" {
        let _ = ready.send(Negotiated {
            pin: String::new(),
            audio: None,
        });
        return wire::plain(local, remote, stop);
    }
    let offered = types(&mut remote)?;
    if !offered.contains(&SUITE_SECURITY) {
        let _ = ready.send(Negotiated {
            pin: String::new(),
            audio: None,
        });
        send_types(&mut local, &offered)?;
        return wire::plain(local, remote, stop);
    }
    // Do not drop the actual target's UltraVNC capability marker when replacing
    // its authentication with local VNCAuth + remote suite TLS. The native
    // Viewer enables its file-transfer menu only after this continuation.
    let ultra = offered.contains(&ULTRA_VNC);
    send_types(&mut local, if ultra { &[ULTRA_VNC, 2] } else { &[2] })?;
    let mut selected = [0];
    local.read_exact(&mut selected).map_err(|e| e.to_string())?;
    if ultra && selected == [ULTRA_VNC] {
        local.write_all(&AUTH_CONTINUE).map_err(|e| e.to_string())?;
        send_types(&mut local, &[2])?;
        local.read_exact(&mut selected).map_err(|e| e.to_string())?;
    }
    if selected != [2] {
        return Err("Native Viewer must select VNCAuth".into());
    }
    remote
        .write_all(&[SUITE_SECURITY])
        .map_err(|e| e.to_string())?;
    let mut tls = audio::client_tls(remote)?;
    let mut magic = [0; 8];
    tls.read_exact(&mut magic).map_err(|e| e.to_string())?;
    if &magic != SUITE_MAGIC {
        return Err("Target does not implement VNC Suite negotiation".into());
    }
    let pin = audio::peer_pin(&tls)?;
    wire::transfer::<16>(&mut tls, &mut local)?;
    wire::transfer::<16>(&mut local, &mut tls)?;
    let mut result = [0; 4];
    tls.read_exact(&mut result).map_err(|e| e.to_string())?;
    if result == [0; 4] {
        let mut size = [0; 4];
        tls.read_exact(&mut size).map_err(|e| e.to_string())?;
        let size = u32::from_be_bytes(size) as usize;
        if size > 4096 {
            return Err("Invalid suite metadata size".into());
        }
        let mut bytes = vec![0; size];
        tls.read_exact(&mut bytes).map_err(|e| e.to_string())?;
        let meta: Metadata = serde_json::from_slice(&bytes).map_err(|e| e.to_string())?;
        let audio = match meta.audio_port {
            Some(port)
                if port > 0
                    && security::unhex(&meta.ticket)
                        .map(|x| x.len() == 32)
                        .unwrap_or(false) =>
            {
                Some(AudioSession {
                    port,
                    ticket: meta.ticket,
                    pin: pin.clone(),
                })
            }
            Some(_) => return Err("Invalid audio capability".into()),
            None => None,
        };
        let _ = ready.send(Negotiated { pin, audio });
    }
    local.write_all(&result).map_err(|e| e.to_string())?;
    wire::tls(tls.conn.into(), tls.sock, local, stop)
}
pub fn suite(
    spec: AppSpec,
    stop: Arc<AtomicBool>,
    synthetic: bool,
    ready: Sender<Result<(), String>>,
    events: Option<SyncSender<ConnectionEvent>>,
) -> Result<(), String> {
    let tickets = Arc::new(Tickets::default());
    let (tx, rx) = std::sync::mpsc::channel();
    let (p, s, t, r) = (spec.clone(), stop.clone(), tickets.clone(), tx.clone());
    let video = std::thread::spawn(move || serve(p, s, t, r, events));
    let audio = if spec.config["AudioEnabled"].as_bool().unwrap_or(true) {
        let (p, s) = (spec.clone(), stop.clone());
        Some(std::thread::spawn(move || {
            audio::serve(p, s, synthetic, Some(tx), tickets)
        }))
    } else {
        None
    };
    let mut failure = None;
    for _ in 0..if audio.is_some() { 2 } else { 1 } {
        match rx.recv_timeout(Duration::from_secs(15)) {
            Ok(Ok(())) => {}
            Ok(Err(e)) => {
                failure = Some(e);
                break;
            }
            Err(e) => {
                failure = Some(e.to_string());
                break;
            }
        }
    }
    if let Some(error) = failure {
        stop.store(true, Ordering::SeqCst);
        let _ = ready.send(Err(error.clone()));
        let _ = video.join();
        if let Some(worker) = audio {
            let _ = worker.join();
        }
        return Err(error);
    }
    let _ = ready.send(Ok(()));
    spec.log("VNC transport ready; audio negotiated after VNC login");
    while !stop.load(Ordering::Relaxed)
        && !video.is_finished()
        && audio.as_ref().map(|w| !w.is_finished()).unwrap_or(true)
    {
        std::thread::sleep(Duration::from_millis(100));
    }
    stop.store(true, Ordering::SeqCst);
    let result = video.join().map_err(|_| "VNC transport panicked")?;
    if let Some(worker) = audio {
        worker.join().map_err(|_| "Audio transport panicked")??;
    }
    result
}

#[cfg(test)]
mod tests {
    use super::*;
    use rustls::pki_types::PrivatePkcs8KeyDer;
    use std::{sync::mpsc, thread};

    #[derive(Clone, Copy, PartialEq, Eq)]
    enum Method {
        Legacy,
        Standard,
        UltraVnc,
        Suite,
    }

    fn read<const N: usize>(stream: &mut impl Read) -> [u8; N] {
        let mut data = [0; N];
        stream.read_exact(&mut data).unwrap();
        data
    }

    fn exercise(method: Method, accepted: bool) {
        let front = TcpListener::bind(("127.0.0.1", 0)).unwrap();
        let backend = TcpListener::bind(("127.0.0.1", 0)).unwrap();
        let address = front.local_addr().unwrap();
        let spec = AppSpec {
            dir: Default::default(),
            exe: Default::default(),
            role: "S".into(),
            name: "Fixture".into(),
            title: "Fixture".into(),
            custom_name: true,
            config: serde_json::json!({"CorePort":backend.local_addr().unwrap().port(),"AudioEnabled":false}),
        };
        let (events, rx) = mpsc::sync_channel(8);
        let certificate =
            rcgen::generate_simple_self_signed(vec!["vnc-audio.local".into()]).unwrap();
        let config = rustls::ServerConfig::builder()
            .with_no_client_auth()
            .with_single_cert(
                vec![certificate.cert.der().clone()],
                PrivatePkcs8KeyDer::from(certificate.key_pair.serialize_der()).into(),
            )
            .unwrap();
        let relay = thread::spawn(move || {
            let (socket, _) = front.accept().unwrap();
            socket
                .set_read_timeout(Some(Duration::from_secs(5)))
                .unwrap();
            server_peer(
                socket,
                &spec,
                Arc::new(AtomicBool::new(false)),
                Arc::new(Tickets::default()),
                Arc::new(config),
                Some(&events),
            )
            .unwrap();
        });
        let core = thread::spawn(move || {
            let (mut socket, _) = backend.accept().unwrap();
            socket
                .set_read_timeout(Some(Duration::from_secs(5)))
                .unwrap();
            socket.write_all(b"RFB 003.008\n").unwrap();
            let version = read::<12>(&mut socket);
            assert_eq!(
                &version,
                match method {
                    Method::Legacy => b"RFB 003.003\n",
                    Method::Standard => b"RFB 003.007\n",
                    _ => b"RFB 003.008\n",
                }
            );
            if method == Method::Legacy {
                socket
                    .write_all(&u32::from(VNC_AUTH).to_be_bytes())
                    .unwrap();
            } else if matches!(method, Method::UltraVnc | Method::Suite) {
                send_types(&mut socket, &[ULTRA_VNC, VNC_AUTH]).unwrap();
                assert_eq!(read::<1>(&mut socket), [ULTRA_VNC]);
                socket.write_all(&AUTH_CONTINUE).unwrap();
                send_types(&mut socket, &[VNC_AUTH]).unwrap();
                assert_eq!(read::<1>(&mut socket), [VNC_AUTH]);
            } else {
                send_types(&mut socket, &[VNC_AUTH]).unwrap();
                assert_eq!(read::<1>(&mut socket), [VNC_AUTH]);
            }
            socket.write_all(&[41; 16]).unwrap();
            assert_eq!(read::<16>(&mut socket), [8; 16]);
            socket
                .write_all(&u32::from(!accepted).to_be_bytes())
                .unwrap();
            if accepted {
                assert_eq!(read::<1>(&mut socket), [1]);
                socket.write_all(b"desktop").unwrap();
            }
            let _ = socket.read(&mut [0]);
        });
        let mut client = TcpStream::connect(address).unwrap();
        client
            .set_read_timeout(Some(Duration::from_secs(5)))
            .unwrap();
        assert_eq!(&read::<12>(&mut client), b"RFB 003.008\n");
        client
            .write_all(match method {
                Method::Legacy => b"RFB 003.003\n",
                Method::Standard => b"RFB 003.007\n",
                _ => b"RFB 003.008\n",
            })
            .unwrap();
        if method == Method::Legacy {
            assert_eq!(
                u32::from_be_bytes(read::<4>(&mut client)),
                u32::from(VNC_AUTH)
            );
        } else {
            let offered = types(&mut client).unwrap();
            let selected = match method {
                Method::UltraVnc => ULTRA_VNC,
                Method::Suite => SUITE_SECURITY,
                _ => VNC_AUTH,
            };
            assert!(offered.contains(&selected));
            client.write_all(&[selected]).unwrap();
            if method == Method::UltraVnc {
                assert_eq!(read::<4>(&mut client), AUTH_CONTINUE);
                assert_eq!(types(&mut client).unwrap(), [VNC_AUTH]);
                client.write_all(&[VNC_AUTH]).unwrap();
            }
        }

        fn complete(
            client: &mut (impl Read + Write),
            rx: &mpsc::Receiver<ConnectionEvent>,
            accepted: bool,
            suite: bool,
        ) {
            assert_eq!(read::<16>(client), [41; 16]);
            assert_eq!(rx.try_recv(), Err(mpsc::TryRecvError::Empty));
            client.write_all(&[8; 16]).unwrap();
            client.flush().unwrap();
            assert_eq!(u32::from_be_bytes(read::<4>(client)), u32::from(!accepted));
            if accepted {
                assert_eq!(
                    rx.recv_timeout(Duration::from_secs(5)).unwrap(),
                    ConnectionEvent::Connected
                );
                if suite {
                    let length = u32::from_be_bytes(read::<4>(client)) as usize;
                    let mut bytes = vec![0; length];
                    client.read_exact(&mut bytes).unwrap();
                    let metadata: Metadata = serde_json::from_slice(&bytes).unwrap();
                    assert!(metadata.audio_port.is_none());
                }
                client.write_all(&[1]).unwrap();
                client.flush().unwrap();
                assert_eq!(&read::<7>(client), b"desktop");
            }
        }

        if method == Method::Suite {
            let mut tls = audio::client_tls(client).unwrap();
            assert_eq!(&read::<8>(&mut tls), SUITE_MAGIC);
            complete(&mut tls, &rx, accepted, true);
        } else {
            complete(&mut client, &rx, accepted, false);
            drop(client);
        }
        if accepted {
            assert_eq!(
                rx.recv_timeout(Duration::from_secs(5)).unwrap(),
                ConnectionEvent::Disconnected
            );
        }
        relay.join().unwrap();
        core.join().unwrap();
        assert_eq!(rx.try_recv(), Err(mpsc::TryRecvError::Disconnected));
    }

    #[test]
    fn reports_only_authenticated_connections_for_native_and_tls_clients() {
        for method in [
            Method::Legacy,
            Method::Standard,
            Method::UltraVnc,
            Method::Suite,
        ] {
            exercise(method, true);
            exercise(method, false);
        }
    }
}
