use std::net::IpAddr;

use std::net::{Ipv4Addr, Ipv6Addr};

/// This machine's addresses another machine could reach it on: neither loopback nor link-local.
pub fn addresses() -> Vec<IpAddr> {
    let mut head: *mut libc::ifaddrs = std::ptr::null_mut();
    if unsafe { libc::getifaddrs(&mut head) } != 0 {
        return Vec::new();
    }
    let mut found = Vec::new();
    let mut at = head;
    while let Some(ifa) = unsafe { at.as_ref() } {
        if ifa.ifa_flags & libc::IFF_UP as libc::c_uint != 0
            && !virtual_bridge(&unsafe { std::ffi::CStr::from_ptr(ifa.ifa_name) }.to_string_lossy())
            && let Some(ip) = unsafe { address(ifa.ifa_addr) }
        {
            found.push(ip);
        }
        at = ifa.ifa_next;
    }
    unsafe { libc::freeifaddrs(head) };
    found.retain(|ip| routable(*ip));
    found.sort();
    found.dedup();
    found
}

/// # Safety
/// `addr` is null or points at a `sockaddr` as large as its family says.
unsafe fn address(addr: *const libc::sockaddr) -> Option<IpAddr> {
    let family = i32::from(unsafe { addr.as_ref() }?.sa_family);
    match family {
        libc::AF_INET => {
            let v4 = unsafe { &*addr.cast::<libc::sockaddr_in>() };
            Some(Ipv4Addr::from(u32::from_be(v4.sin_addr.s_addr)).into())
        }
        libc::AF_INET6 => {
            let v6 = unsafe { &*addr.cast::<libc::sockaddr_in6>() };
            Some(Ipv6Addr::from(v6.sin6_addr.s6_addr).into())
        }
        _ => None,
    }
}

/// Container and VM bridges: an address only this machine's own guests can reach.
fn virtual_bridge(name: &str) -> bool {
    [
        "docker", "br-", "veth", "virbr", "cni", "podman", "lxcbr", "flannel", "vboxnet", "vmnet",
    ]
    .iter()
    .any(|prefix| name.starts_with(prefix))
}

fn routable(ip: IpAddr) -> bool {
    match ip {
        IpAddr::V4(v4) => !(v4.is_loopback() || v4.is_link_local() || v4.is_unspecified()),
        IpAddr::V6(v6) => !(v6.is_loopback() || v6.is_unspecified() || v6.segments()[0] & 0xffc0 == 0xfe80),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_bridge_for_containers_is_not_where_a_machine_is() {
        for (name, bridge) in [
            ("docker0", true),
            ("br-5f2c1a", true),
            ("veth12ab", true),
            ("virbr0", true),
            ("eth0", false),
            ("enp0s31f6", false),
            ("wlan0", false),
            ("tailscale0", false),
            ("en0", false),
            ("utun3", false),
        ] {
            assert_eq!(virtual_bridge(name), bridge, "{name}");
        }
    }

    #[test]
    fn loopback_link_local_and_unspecified_addresses_are_not_where_a_machine_is() {
        for (ip, want) in [
            ("192.168.1.6", true),
            ("10.0.0.145", true),
            ("100.64.1.2", true),
            ("2001:db8::5", true),
            ("fd00::5", true),
            ("127.0.0.1", false),
            ("169.254.3.4", false),
            ("0.0.0.0", false),
            ("::1", false),
            ("::", false),
            ("fe80::1c2:3ff:fe04:506", false),
        ] {
            assert_eq!(routable(ip.parse().unwrap()), want, "{ip}");
        }
    }
}
