//! Who is asking: the client's address behind the proxies that are trusted to name it
//! (Express's `trust proxy` setting, `req.ip` and `req.protocol`).

use std::fmt;
use std::net::{IpAddr, Ipv4Addr};

use http::{HeaderMap, HeaderName};

use crate::config::TrustProxy;
use crate::js;

static X_FORWARDED_FOR: HeaderName = HeaderName::from_static("x-forwarded-for");
static X_FORWARDED_PROTO: HeaderName = HeaderName::from_static("x-forwarded-proto");

/// Whose word is taken for the address of the client: the `trust proxy` setting, read once.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Trust {
    /// Nobody: the client is whoever connects
    None,
    /// Everybody: the client is the first address of `X-Forwarded-For`
    All,
    /// The nearest so many addresses, the connection's being the first
    Hops(u32),
    /// The proxies in these networks
    Nets(Vec<Net>),
}

/// A network of addresses: an address and how many of its leading bits count.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Net {
    address: IpAddr,
    prefix: u8,
}

impl Trust {
    /// The setting, checked: a list names addresses ("10.0.0.1"), networks ("10.0.0.0/8",
    /// "192.168.0.0/255.255.0.0") and the names "loopback", "linklocal" and "uniquelocal".
    /// An entry that is none of these is refused with the words Express refuses it with,
    /// so a wrong setting stops the service at its start and not at the first request.
    pub fn new(setting: &TrustProxy) -> Result<Self, String> {
        Ok(match setting {
            TrustProxy::None => Self::None,
            TrustProxy::All => Self::All,
            TrustProxy::Hops(hops) => Self::Hops(*hops),
            TrustProxy::List(list) => {
                let mut nets = Vec::new();
                for entry in list.split(',').map(js::trim) {
                    match entry {
                        "loopback" => nets.extend([net("127.0.0.1/8")?, net("::1/128")?]),
                        "linklocal" => nets.extend([net("169.254.0.0/16")?, net("fe80::/10")?]),
                        "uniquelocal" => nets.extend([net("10.0.0.0/8")?, net("172.16.0.0/12")?, net("192.168.0.0/16")?, net("fc00::/7")?]),
                        entry => nets.push(net(entry)?),
                    }
                }
                Self::Nets(nets)
            }
        })
    }

    /// Whether the address `hop` steps away is trusted to name the one behind it. What is
    /// no address is trusted only by its place.
    pub(crate) fn trusts(&self, address: Option<IpAddr>, hop: u32) -> bool {
        match self {
            Self::None => false,
            Self::All => true,
            Self::Hops(hops) => hop < *hops,
            Self::Nets(nets) => address.is_some_and(|address| nets.iter().any(|net| net.contains(address))),
        }
    }

    /// The client's address (`req.ip`): the connection's, or, behind trusted proxies, the
    /// nearest entry of `X-Forwarded-For` that no trusted proxy wrote (the farthest one
    /// when all are trusted).
    pub(crate) fn client<'h>(&self, peer: IpAddr, headers: &'h HeaderMap) -> ClientAddr<'h> {
        if !self.trusts(Some(peer), 0) {
            return ClientAddr::Addr(peer);
        }
        let mut hop = 1;
        let mut farthest = None;
        // From the nearest proxy to the farthest: the header's last entry first
        for line in headers.get_all(&X_FORWARDED_FOR).iter().rev() {
            for entry in line.to_str().unwrap_or("").rsplit(',').map(|entry| entry.trim_matches(' ')).filter(|entry| !entry.is_empty()) {
                if !self.trusts(entry.parse().ok().map(canonical), hop) {
                    return ClientAddr::Named(entry);
                }
                farthest = Some(entry);
                hop += 1;
            }
        }
        farthest.map_or(ClientAddr::Addr(peer), ClientAddr::Named)
    }

    /// "http", or what a trusted proxy says the client used (`req.protocol`): the first
    /// value of `X-Forwarded-Proto`.
    pub(crate) fn protocol<'h>(&self, peer: IpAddr, headers: &'h HeaderMap) -> &'h str {
        if !self.trusts(Some(peer), 0) {
            return "http";
        }
        match headers.get(&X_FORWARDED_PROTO).and_then(|value| value.to_str().ok()) {
            Some(named) if !named.is_empty() => js::trim(named.split(',').next().unwrap_or(named)),
            _ => "http",
        }
    }
}

/// An IPv4 address written as an IPv6 one ("::ffff:10.0.0.1") is the IPv4 address.
pub(crate) fn canonical(address: IpAddr) -> IpAddr {
    address.to_canonical()
}

/// "address", "address/bits" or "address/mask" as a network.
fn net(note: &str) -> Result<Net, String> {
    let (address, range) = match note.rfind('/') {
        Some(at) => (&note[..at], Some(&note[at + 1..])),
        None => (note, None),
    };
    let address: IpAddr = address.parse().map_err(|_| format!("invalid IP address: {address}"))?;
    // Without a range, an IPv4 address in IPv6 writing is kept as IPv4
    let address = if range.is_none() { canonical(address) } else { address };
    let max = if address.is_ipv4() { 32 } else { 128 };
    let prefix = match range {
        None => Some(max),
        Some(bits) if !bits.is_empty() && bits.bytes().all(|byte| byte.is_ascii_digit()) => bits.parse::<u32>().ok(),
        Some(mask) if address.is_ipv4() => mask.parse::<Ipv4Addr>().ok().and_then(|mask| {
            let mask = u32::from(mask);
            (mask.leading_ones() + mask.trailing_zeros() == 32).then(|| mask.leading_ones())
        }),
        Some(_) => None,
    };
    match prefix.and_then(|prefix| u8::try_from(prefix).ok()) {
        Some(prefix) if prefix > 0 && u32::from(prefix) <= max => Ok(Net { address, prefix }),
        _ => Err(format!("invalid range on address: {note}")),
    }
}

impl Net {
    /// Whether `address` (never an IPv4 address in IPv6 writing) is in the network. An
    /// IPv4 address is in an IPv6 network when its IPv6 writing is.
    fn contains(&self, address: IpAddr) -> bool {
        let leading = |bits: u128, width: u32| bits >> (width - u32::from(self.prefix));
        match (self.address, address) {
            (IpAddr::V4(net), IpAddr::V4(address)) => leading(u128::from(u32::from(net)), 32) == leading(u128::from(u32::from(address)), 32),
            (IpAddr::V6(net), IpAddr::V6(address)) => leading(u128::from(net), 128) == leading(u128::from(address), 128),
            (IpAddr::V6(net), IpAddr::V4(address)) => leading(u128::from(net), 128) == leading(u128::from(address.to_ipv6_mapped()), 128),
            (IpAddr::V4(_), IpAddr::V6(_)) => false,
        }
    }
}

/// The address of a client.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ClientAddr<'a> {
    /// The address that connected
    Addr(IpAddr),
    /// What a trusted proxy wrote into `X-Forwarded-For`, as it wrote it: an address, as a
    /// rule, but nothing checks that
    Named(&'a str),
}

impl ClientAddr<'_> {
    /// The address, when it is one.
    pub fn addr(&self) -> Option<IpAddr> {
        match self {
            Self::Addr(address) => Some(*address),
            Self::Named(named) => named.parse().ok().map(canonical),
        }
    }
}

impl fmt::Display for ClientAddr<'_> {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Addr(address) => address.fmt(f),
            Self::Named(named) => f.write_str(named),
        }
    }
}

#[cfg(test)]
#[path = "client_test.rs"]
mod tests;
