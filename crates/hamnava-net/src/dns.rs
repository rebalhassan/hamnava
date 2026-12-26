//! Connection-time DNS checks. Hostname validation alone cannot prevent SSRF.

use std::io;
use std::net::{SocketAddr, ToSocketAddrs};

use reqwest::dns::{Addrs, Name, Resolve, Resolving};

use crate::policy::is_public_address;

/// Internal resolver; the containing module is private.
pub struct GuardedResolver;

fn checked_addresses(name: &str, addresses: Vec<SocketAddr>) -> io::Result<Addrs> {
    let explicit_localhost = name.eq_ignore_ascii_case("localhost");
    if addresses.is_empty()
        || addresses.iter().any(|address| {
            if explicit_localhost {
                !address.ip().is_loopback()
            } else {
                !is_public_address(address.ip())
            }
        })
    {
        return Err(io::Error::new(
            io::ErrorKind::PermissionDenied,
            "DNS destination denied by network policy",
        ));
    }
    Ok(Box::new(addresses.into_iter()))
}

impl Resolve for GuardedResolver {
    fn resolve(&self, name: Name) -> Resolving {
        let name = name.as_str().to_owned();
        Box::pin(async move {
            // The returned, vetted addresses are used by the connection itself;
            // there is no second DNS lookup between validation and connect.
            let addresses = tokio::task::spawn_blocking({
                let name = name.clone();
                move || (name.as_str(), 0).to_socket_addrs().map(Iterator::collect)
            })
            .await??;
            Ok(checked_addresses(&name, addresses)?)
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn address(ip: &str) -> SocketAddr {
        SocketAddr::new(ip.parse().unwrap(), 443)
    }

    #[test]
    fn rejects_private_resolution_and_mixed_public_private_answers() {
        for ip in [
            "127.0.0.1",
            "10.1.2.3",
            "169.254.169.254",
            "::1",
            "fd00::1",
            "::ffff:127.0.0.1",
            "0.0.0.0",
            "224.0.0.1",
            "100.64.1.2",
        ] {
            assert!(checked_addresses("remote.example", vec![address(ip)]).is_err());
            assert!(
                checked_addresses("remote.example", vec![address("8.8.8.8"), address(ip)]).is_err()
            );
        }
        assert!(checked_addresses("remote.example", vec![]).is_err());
    }

    #[test]
    fn permits_only_loopback_for_the_explicit_localhost_name() {
        assert!(checked_addresses("localhost", vec![address("127.0.0.1"), address("::1")]).is_ok());
        assert!(checked_addresses("localhost", vec![address("8.8.8.8")]).is_err());
        assert!(checked_addresses("localhost.evil.example", vec![address("127.0.0.1")]).is_err());
        assert!(checked_addresses(
            "public.example",
            vec![address("8.8.8.8"), address("2606:4700:4700::1111")]
        )
        .is_ok());
    }
}
