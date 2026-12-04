//! Canonical IP, hostname, and host classification for SSRF defense.
//!
//! Single source of truth shared across `hkask-mcp-server`, `hkask-wallet-core`,
//! `kask_bridge`, and every network-reaching MCP server so address blocklists
//! cannot drift between crates.

use std::net::{IpAddr, Ipv4Addr, Ipv6Addr};

use url::Host;

/// Extract an embedded IPv4 address from an IPv6 representation, if any.
///
/// Covers:
/// - IPv4-mapped (`::ffff:a.b.c.d`)
/// - Deprecated IPv4-compatible (`::a.b.c.d`, excluding `::` and `::1`)
/// - NAT64 well-known prefix (`64:ff9b::/96`)
#[must_use]
pub fn embedded_ipv4(v6: Ipv6Addr) -> Option<Ipv4Addr> {
    if let Some(mapped) = v6.to_ipv4_mapped() {
        return Some(mapped);
    }
    let segs = v6.segments();
    let is_compatible =
        segs[0..6].iter().all(|&s| s == 0) && !v6.is_unspecified() && !v6.is_loopback();
    let is_nat64 = segs[0] == 0x0064 && segs[1] == 0xff9b && segs[2..6].iter().all(|&s| s == 0);
    if is_compatible || is_nat64 {
        Some(Ipv4Addr::new(
            (segs[6] >> 8) as u8,
            segs[6] as u8,
            (segs[7] >> 8) as u8,
            segs[7] as u8,
        ))
    } else {
        None
    }
}

/// Whether `ip` is a loopback destination (IPv4 `127.0.0.0/8`, IPv6 `::1`, or
/// IPv6-embedded IPv4 loopback).
#[must_use]
pub fn is_loopback_ip(ip: IpAddr) -> bool {
    match ip {
        IpAddr::V4(v4) => v4.is_loopback(),
        IpAddr::V6(v6) => v6.is_loopback() || embedded_ipv4(v6).is_some_and(|v4| v4.is_loopback()),
    }
}

/// Whether `ip` is an unspecified / "this network" destination (`0.0.0.0/8`,
/// `::`, or IPv6-embedded `0.0.0.0/8`).
#[must_use]
pub fn is_unspecified_ip(ip: IpAddr) -> bool {
    match ip {
        IpAddr::V4(v4) => v4.octets()[0] == 0,
        IpAddr::V6(v6) => {
            v6.is_unspecified() || embedded_ipv4(v6).is_some_and(|v4| v4.octets()[0] == 0)
        }
    }
}

/// Whether `ip` falls in any non-publicly-routable IPv4 range:
/// `0.0.0.0/8`, loopback, RFC1918 private, link-local (`169.254/16`),
/// CGNAT (`100.64/10`), IETF protocol assignments (`192.0.0/24`),
/// documentation (`192.0.2/24`, `198.51.100/24`, `203.0.113/24`),
/// benchmarking (`198.18/15`), multicast (`224/4`), reserved/broadcast (`240/4`).
#[must_use]
pub fn is_non_public_ipv4(ip: Ipv4Addr) -> bool {
    let o = ip.octets();
    let is_this_network = o[0] == 0;
    let is_cgnat = o[0] == 100 && (o[1] & 0b1100_0000) == 64;
    let is_ietf_protocol = o[0] == 192 && o[1] == 0 && o[2] == 0;
    let is_benchmarking = o[0] == 198 && (o[1] & 0xfe) == 18;
    let is_documentation = (o[0] == 192 && o[1] == 0 && o[2] == 2)
        || (o[0] == 198 && o[1] == 51 && o[2] == 100)
        || (o[0] == 203 && o[1] == 0 && o[2] == 113);
    let is_reserved = o[0] >= 240;

    is_this_network
        || ip.is_loopback()
        || ip.is_private()
        || ip.is_link_local()
        || ip.is_unspecified()
        || ip.is_broadcast()
        || ip.is_multicast()
        || is_cgnat
        || is_ietf_protocol
        || is_benchmarking
        || is_documentation
        || is_reserved
}

/// Whether `ip` uses the NAT64 well-known prefix (`64:ff9b::/96`).
#[must_use]
pub fn is_nat64_ipv6(ip: Ipv6Addr) -> bool {
    let segs = ip.segments();
    segs[0] == 0x0064 && segs[1] == 0xff9b && segs[2..6].iter().all(|&s| s == 0)
}

/// Whether `ip` falls in any non-publicly-routable IPv6 range:
/// loopback (`::1`), unspecified (`::`), multicast (`ff00::/8`), ULA (`fc00::/7`),
/// link-local (`fe80::/10`), deprecated site-local (`fec0::/10`),
/// documentation (`2001:db8::/32`), 6to4 (`2002::/16`),
/// or any IPv4-mapped/compatible/NAT64 embedding a non-public IPv4.
#[must_use]
pub fn is_non_public_ipv6(ip: Ipv6Addr) -> bool {
    if let Some(v4) = ip.to_ipv4_mapped() {
        return is_non_public_ipv4(v4);
    }
    let segs = ip.segments();
    let is_ula = (segs[0] & 0xfe00) == 0xfc00;
    let is_link_local = (segs[0] & 0xffc0) == 0xfe80;
    // Deprecated site-local (RFC 3879). The media widget carried this range
    // in its own private copy; the canonical guard owns it now so both the
    // URL/host gates and the widget reject it.
    let is_site_local = (segs[0] & 0xffc0) == 0xfec0;
    let is_documentation = segs[0] == 0x2001 && segs[1] == 0x0db8;
    let is_6to4 = segs[0] == 0x2002;

    ip.is_loopback()
        || ip.is_unspecified()
        || ip.is_multicast()
        || is_ula
        || is_link_local
        || is_site_local
        || is_documentation
        || is_6to4
        || embedded_ipv4(ip).is_some_and(is_non_public_ipv4)
}

/// Whether `ip` is a publicly routable IPv4 address.
#[must_use]
pub fn is_public_ipv4(ip: Ipv4Addr) -> bool {
    !is_non_public_ipv4(ip)
}

/// Whether `ip` is a publicly routable IPv6 address.
#[must_use]
pub fn is_public_ipv6(ip: Ipv6Addr) -> bool {
    !is_non_public_ipv6(ip)
}

/// Whether `ip` is a publicly routable IP address.
#[must_use]
pub fn is_public_ip(ip: IpAddr) -> bool {
    match ip {
        IpAddr::V4(v4) => is_public_ipv4(v4),
        IpAddr::V6(v6) => is_public_ipv6(v6),
    }
}

/// Whether `ip` is non-public *excluding* loopback and unspecified (used when
/// callers gate loopback and unspecified with distinct error variants).
#[must_use]
pub fn is_private_or_reserved_ip(ip: IpAddr) -> bool {
    !is_public_ip(ip) && !is_loopback_ip(ip) && !is_unspecified_ip(ip)
}

/// Normalize a hostname by trimming trailing dots, stripping optional IPv6
/// brackets, and lowercasing ASCII.
#[must_use]
pub fn normalize_host(raw: &str) -> String {
    let trimmed = raw.trim().trim_end_matches('.').to_ascii_lowercase();
    trimmed
        .strip_prefix('[')
        .and_then(|s| s.strip_suffix(']'))
        .unwrap_or(&trimmed)
        .to_string()
}

/// Whether `host` names a loopback destination (`localhost`, `*.localhost`, or
/// any loopback IP literal such as `127.0.0.1`, `::1`, `[::1]`).
#[must_use]
pub fn is_loopback_hostname(host: &str) -> bool {
    let norm = normalize_host(host);
    if norm == "localhost" || norm.ends_with(".localhost") {
        return true;
    }
    norm.parse::<IpAddr>().is_ok_and(is_loopback_ip)
}

/// Whether a DNS hostname is outside reserved local/internal suffixes
/// (`localhost`, `local`, `internal`, `localdomain`, `home.arpa`, `lan`).
#[must_use]
pub fn is_public_hostname(host: &str) -> bool {
    let norm = normalize_host(host);
    if norm.is_empty() {
        return false;
    }
    for suffix in [
        "localhost",
        "local",
        "internal",
        "localdomain",
        "home.arpa",
        "lan",
    ] {
        if norm == suffix || norm.ends_with(&format!(".{suffix}")) {
            return false;
        }
    }
    true
}

/// Like [`is_public_hostname`], additionally rejecting single-label hostnames
/// without a dot (for strict public HTTPS/LNURL/mint endpoints).
#[must_use]
pub fn is_public_fqdn(host: &str) -> bool {
    let norm = normalize_host(host);
    is_public_hostname(&norm) && norm.contains('.')
}

/// Whether a parsed `url::Host` is publicly routable (literal IP or public domain).
#[must_use]
pub fn is_public_host(host: Host<&str>) -> bool {
    match host {
        Host::Domain(name) => is_public_hostname(name),
        Host::Ipv4(v4) => is_public_ipv4(v4),
        Host::Ipv6(v6) => is_public_ipv6(v6),
    }
}

/// Whether a parsed `url::Host` is loopback.
#[must_use]
pub fn is_loopback_host(host: Host<&str>) -> bool {
    match host {
        Host::Domain(name) => {
            let norm = normalize_host(name);
            norm == "localhost" || norm.ends_with(".localhost")
        }
        Host::Ipv4(v4) => v4.is_loopback(),
        Host::Ipv6(v6) => is_loopback_ip(IpAddr::V6(v6)),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn ipv4_blocks_all_non_public_ranges() {
        for blocked in [
            "0.0.0.0",
            "0.1.2.3",
            "10.0.0.1",
            "100.64.0.1",
            "100.127.255.254",
            "127.0.0.1",
            "169.254.169.254",
            "172.16.0.1",
            "192.0.0.1",
            "192.0.2.1",
            "192.168.1.1",
            "198.18.0.1",
            "198.51.100.1",
            "203.0.113.1",
            "224.0.0.1",
            "240.0.0.1",
            "255.255.255.255",
        ] {
            let ip: IpAddr = blocked.parse().unwrap();
            assert!(!is_public_ip(ip), "{blocked} must be non-public");
        }
        for public in ["1.1.1.1", "8.8.8.8", "93.184.216.34", "172.32.0.1"] {
            let ip: IpAddr = public.parse().unwrap();
            assert!(is_public_ip(ip), "{public} must be public");
        }
    }

    #[test]
    fn ipv6_blocks_ula_link_local_nat64_and_mapped_private() {
        for blocked in [
            "::",
            "::1",
            "fc00::1",
            "fd12:3456::1",
            "fe80::1",
            "fec0::1",
            "2001:db8::1",
            "2002:7f00:0001::1",
            "64:ff9b::127.0.0.1",
            "64:ff9b::169.254.169.254",
            "::ffff:127.0.0.1",
            "::ffff:10.0.0.1",
            "::ffff:100.64.0.1",
            "::127.0.0.1",
            "ff02::1",
        ] {
            let ip: IpAddr = blocked.parse().unwrap();
            assert!(!is_public_ip(ip), "{blocked} must be non-public");
        }
        for public in [
            "2001:4860:4860::8888",
            "2606:4700:4700::1111",
            "::ffff:8.8.8.8",
        ] {
            let ip: IpAddr = public.parse().unwrap();
            assert!(is_public_ip(ip), "{public} must be public");
        }
    }

    #[test]
    fn hostnames_reject_local_and_internal_suffixes() {
        for bad in [
            "",
            "localhost",
            "LOCALHOST.",
            "api.localhost",
            "printer.local",
            "metadata.internal",
            "box.localdomain",
            "router.home.arpa",
            "nas.lan",
        ] {
            assert!(!is_public_hostname(bad), "{bad} must be rejected");
        }
        assert!(is_public_hostname("example.com"));
        assert!(is_public_fqdn("example.com"));
        assert!(!is_public_fqdn("intranet"));
    }
}
/// Proof layer (kask/docs/reference/testing-protocol.md): the IP
/// classification core is allocation-free and total, so Kani can exhaust
/// every IPv4/IPv6 address. The String/URL helpers (`relay_url_key`,
/// `normalize_host`, hostname checks) allocate and stay at the example and
/// property layers.
///
/// Bound: one symbolic IPv4 or IPv6 address per harness; the range harnesses
/// use a symbolic selector and symbolic octets. Nothing beyond the stated
/// address domain is claimed.
#[cfg(kani)]
mod proofs {
    use super::*;

    /// Totality: every pure IP classifier is panic-free over every address.
    #[kani::proof]
    fn net_guard_ip_classification_is_total() {
        let v4 = Ipv4Addr::new(kani::any(), kani::any(), kani::any(), kani::any());
        let v6 = Ipv6Addr::from(kani::any::<[u8; 16]>());
        let ip4 = IpAddr::V4(v4);
        let ip6 = IpAddr::V6(v6);
        let _ = embedded_ipv4(v6);
        let _ = is_loopback_ip(ip4);
        let _ = is_loopback_ip(ip6);
        let _ = is_unspecified_ip(ip4);
        let _ = is_unspecified_ip(ip6);
        let _ = is_non_public_ipv4(v4);
        let _ = is_nat64_ipv6(v6);
        let _ = is_non_public_ipv6(v6);
        let _ = is_public_ipv4(v4);
        let _ = is_public_ipv6(v6);
        let _ = is_public_ip(ip4);
        let _ = is_public_ip(ip6);
        let _ = is_private_or_reserved_ip(ip4);
        let _ = is_private_or_reserved_ip(ip6);
    }

    /// Embedded-IPv4 extraction round-trips for the two constructed forms:
    /// IPv4-mapped (`::ffff:a.b.c.d`) and NAT64 (`64:ff9b::a.b.c.d`).
    #[kani::proof]
    fn embedded_ipv4_mapped_and_nat64_roundtrip() {
        let bytes: [u8; 4] = kani::any();
        let v4 = Ipv4Addr::new(bytes[0], bytes[1], bytes[2], bytes[3]);
        let hi = u16::from_be_bytes([bytes[0], bytes[1]]);
        let lo = u16::from_be_bytes([bytes[2], bytes[3]]);
        let mapped = Ipv6Addr::new(0, 0, 0, 0, 0, 0xffff, hi, lo);
        assert_eq!(embedded_ipv4(mapped), Some(v4));
        let nat64 = Ipv6Addr::new(0x0064, 0xff9b, 0, 0, 0, 0, hi, lo);
        assert_eq!(embedded_ipv4(nat64), Some(v4));
    }

    /// Consistency: whenever an IPv6 address embeds an IPv4 address, the
    /// IPv6 non-public verdict is exactly the embedded IPv4 verdict. The
    /// mapped/compatible/NAT64 prefixes do not overlap the other special
    /// IPv6 ranges, so no other branch can change the result.
    #[kani::proof]
    fn embedded_ipv4_consistent_with_non_public_ipv6() {
        let v6 = Ipv6Addr::from(kani::any::<[u8; 16]>());
        if let Some(v4) = embedded_ipv4(v6) {
            assert_eq!(is_non_public_ipv6(v6), is_non_public_ipv4(v4));
        }
    }

    /// Every hand-rolled special IPv4 range is classified non-public:
    /// 0/8, 10/8, 100.64/10, 169.254/16, 172.16/12, 192.168/16,
    /// 198.18/15, 240/4, and the three documentation ranges.
    #[kani::proof]
    fn special_ipv4_ranges_are_non_public() {
        let selector: u8 = kani::any();
        kani::assume(selector < 11);
        let b: u8 = kani::any();
        let c: u8 = kani::any();
        let d: u8 = kani::any();
        let ip = match selector {
            0 => Ipv4Addr::new(0, b, c, d),
            1 => Ipv4Addr::new(10, b, c, d),
            2 => Ipv4Addr::new(100, 64 | (b & 0x3f), c, d),
            3 => Ipv4Addr::new(169, 254, c, d),
            4 => Ipv4Addr::new(172, 16 | (b & 0x0f), c, d),
            5 => Ipv4Addr::new(192, 168, c, d),
            6 => Ipv4Addr::new(198, 18 | (b & 0x01), c, d),
            7 => Ipv4Addr::new(240 | (b & 0x0f), c, d, d),
            8 => Ipv4Addr::new(192, 0, 2, d),
            9 => Ipv4Addr::new(198, 51, 100, d),
            _ => Ipv4Addr::new(203, 0, 113, d),
        };
        assert!(is_non_public_ipv4(ip));
    }

    /// Every hand-rolled special IPv6 range is classified non-public:
    /// ULA, link-local, site-local, documentation, 6to4, multicast,
    /// loopback, and unspecified.
    #[kani::proof]
    fn special_ipv6_ranges_are_non_public() {
        let selector: u8 = kani::any();
        kani::assume(selector < 8);
        let b: u8 = kani::any();
        let c: u16 = kani::any();
        let d: u16 = kani::any();
        let ip = match selector {
            0 => Ipv6Addr::new(0xfc00 | (u16::from(b) & 0x01ff), c, d, 0, 0, 0, 0, 0),
            1 => Ipv6Addr::new(0xfe80 | (u16::from(b) & 0x003f), c, d, 0, 0, 0, 0, 0),
            2 => Ipv6Addr::new(0xfec0 | (u16::from(b) & 0x003f), c, d, 0, 0, 0, 0, 0),
            3 => Ipv6Addr::new(0x2001, 0x0db8, c, d, 0, 0, 0, 0),
            4 => Ipv6Addr::new(0x2002, c, d, 0, 0, 0, 0, 0),
            5 => Ipv6Addr::new(0xff00 | u16::from(b), c, d, 0, 0, 0, 0, 0),
            6 => Ipv6Addr::LOCALHOST,
            _ => Ipv6Addr::UNSPECIFIED,
        };
        assert!(is_non_public_ipv6(ip));
    }
}
