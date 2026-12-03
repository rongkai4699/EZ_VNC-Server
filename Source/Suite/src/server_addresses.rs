use crate::language::t;
use std::{collections::HashSet, net::Ipv4Addr, ptr::null};
use windows_sys::Win32::{
    Foundation::{ERROR_BUFFER_OVERFLOW, ERROR_NO_DATA, NO_ERROR},
    NetworkManagement::{IpHelper::*, Ndis::IfOperStatusUp},
    Networking::WinSock::*,
};

pub fn display(config: &serde_json::Value) -> String {
    let listen = config["VncListen"].as_str().unwrap_or("0.0.0.0");
    if !matches!(listen, "" | "0.0.0.0" | "::") {
        return listen.to_owned();
    }
    match ipv4() {
        Ok(addresses) if !addresses.is_empty() => addresses.join("\r\n"),
        Ok(_) => t("無可用 IP", "No IP address available").into(),
        Err(_) => t("IP 讀取失敗", "Cannot read IP addresses").into(),
    }
}

fn usable(ip: Ipv4Addr) -> bool {
    !ip.is_unspecified() && !ip.is_loopback() && !ip.is_multicast() && !ip.is_broadcast()
}
fn ordered(mut addresses: Vec<(u32, Ipv4Addr)>) -> Vec<String> {
    addresses.sort_unstable();
    let mut seen = HashSet::new();
    addresses
        .into_iter()
        .filter_map(|(_, ip)| (usable(ip) && seen.insert(ip)).then(|| ip.to_string()))
        .collect()
}

pub fn ipv4() -> Result<Vec<String>, String> {
    unsafe {
        let mut size = 15_000u32;
        for _ in 0..3 {
            if size > 16 * 1024 * 1024 {
                return Err("Adapter list too large".into());
            }
            // Both the adapter records and their embedded pointers need alignment.
            let mut buffer = vec![0u64; (size as usize).div_ceil(8)];
            let first = buffer.as_mut_ptr() as *mut IP_ADAPTER_ADDRESSES_LH;
            let result = GetAdaptersAddresses(
                AF_INET as u32,
                GAA_FLAG_SKIP_ANYCAST
                    | GAA_FLAG_SKIP_MULTICAST
                    | GAA_FLAG_SKIP_DNS_SERVER
                    | GAA_FLAG_SKIP_FRIENDLY_NAME,
                null(),
                first,
                &mut size,
            );
            if result == ERROR_BUFFER_OVERFLOW {
                continue;
            }
            if result == ERROR_NO_DATA {
                return Ok(Vec::new());
            }
            if result != NO_ERROR {
                return Err(format!("GetAdaptersAddresses: {result}"));
            }
            let mut addresses = Vec::new();
            let mut adapter = first;
            while !adapter.is_null() {
                let row = &*adapter;
                if row.OperStatus == IfOperStatusUp && row.IfType != 24 {
                    let mut unicast = row.FirstUnicastAddress;
                    while !unicast.is_null() {
                        let item = &*unicast;
                        if (item.DadState == IpDadStatePreferred
                            || item.DadState == IpDadStateDeprecated)
                            && item.Address.iSockaddrLength as usize
                                >= std::mem::size_of::<SOCKADDR_IN>()
                            && !item.Address.lpSockaddr.is_null()
                            && (*item.Address.lpSockaddr).sa_family == AF_INET
                        {
                            let socket = &*(item.Address.lpSockaddr as *const SOCKADDR_IN);
                            let ip = Ipv4Addr::from(socket.sin_addr.S_un.S_addr.to_ne_bytes());
                            addresses.push((row.Ipv4Metric, ip));
                        }
                        unicast = item.Next;
                    }
                }
                adapter = row.Next;
            }
            return Ok(ordered(addresses));
        }
    }
    Err("Adapter list changed repeatedly".into())
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn addresses_are_usable_deduplicated_prioritized_and_respect_bind_address() {
        let ip = |s: &str| s.parse().unwrap();
        assert_eq!(
            ordered(vec![
                (20, ip("192.0.2.10")),
                (10, ip("198.51.100.8")),
                (30, ip("198.51.100.8")),
                (1, ip("127.0.0.1")),
                (1, ip("0.0.0.0")),
                (1, ip("224.0.0.1")),
                (1, ip("255.255.255.255"))
            ]),
            ["198.51.100.8", "192.0.2.10"]
        );
        assert_eq!(
            display(&serde_json::json!({"VncListen":"127.0.0.1"})),
            "127.0.0.1"
        );
        assert_eq!(
            display(&serde_json::json!({"VncListen":"192.0.2.10"})),
            "192.0.2.10"
        );
        // Exercise the actual API/ABI without assuming the test host's topology.
        for value in ipv4().unwrap() {
            assert!(usable(value.parse().unwrap()));
        }
    }
}
