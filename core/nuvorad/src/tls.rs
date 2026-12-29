//! The dashboard's own certificates. An authority made on this machine signs them, and may only
//! sign for local names and private addresses. Its key stays here, encrypted.
use crate::App;
use anyhow::{Context, Result};
use rcgen::{BasicConstraints, CertificateParams, CidrSubnet, DistinguishedName, DnType, ExtendedKeyUsagePurpose, GeneralSubtree, IsCa, Issuer, KeyPair, KeyUsagePurpose, NameConstraints, SanType};
use serde::{Deserialize, Serialize};
use std::net::IpAddr;
use std::sync::{Arc, RwLock};
use tokio_rustls::rustls;
use tokio_rustls::rustls::pki_types::{CertificateDer, PrivateKeyDer, pem::PemObject};

const DAY: i64 = 86400;
/// Some systems refuse certificates that are valid for longer.
const VALID: i64 = 397 * DAY;
const ZONES: [&str; 4] = ["local", "lan", "home.arpa", "internal"];

/// Certificates with their keys, as text.
#[derive(Clone, Default, Serialize, Deserialize)]
pub struct Pair {
    cert: String,
    key: String,
    #[serde(default)]
    names: Vec<String>,
    #[serde(default)]
    from: i64,
    #[serde(default)]
    until: i64,
}

/// Without C code from outside. It lacks the new key exchange against future quantum computers.
#[allow(deprecated)]
fn provider() -> Arc<rustls::crypto::CryptoProvider> {
    Arc::new(rustls::crypto::ring::default_provider())
}
fn private(ip: &IpAddr) -> bool {
    match ip {
        IpAddr::V4(a) => a.is_private() || a.is_link_local() || (a.octets()[0] == 100 && a.octets()[1] & 0xc0 == 64),
        IpAddr::V6(a) => a.segments()[0] & 0xfe00 == 0xfc00,
    }
}
/// Every name and address that leads to this machine at the moment.
fn names() -> Vec<String> {
    let host = common::hw::read("/etc/hostname").unwrap_or_else(|| "nuvora".into()).to_lowercase();
    let mut v: Vec<String> = ZONES.iter().map(|z| format!("{host}.{z}")).collect();
    v.extend(common::screen::addresses().into_iter().map(|(_, ip)| ip).filter(private).map(|ip| ip.to_string()));
    v.dedup();
    v
}
fn day(t: i64) -> Result<time::OffsetDateTime> {
    Ok(time::OffsetDateTime::from_unix_timestamp(t)?)
}
fn authority_params(id: &str) -> Result<CertificateParams> {
    let mut p = CertificateParams::default();
    let mut n = DistinguishedName::new();
    n.push(DnType::OrganizationName, "NuvoraOS");
    // Two servers in one house need names that can be told apart.
    n.push(DnType::CommonName, format!("NuvoraOS local authority {id}"));
    p.distinguished_name = n;
    p.is_ca = IsCa::Ca(BasicConstraints::Constrained(0));
    p.key_usages = vec![KeyUsagePurpose::KeyCertSign, KeyUsagePurpose::CrlSign];
    // Fixed dates: a board without a clock battery does not know the time when this is made.
    (p.not_before, p.not_after) = (rcgen::date_time_ymd(2024, 1, 1), rcgen::date_time_ymd(2049, 12, 31));
    let v6 = |a: &str, n| Ok::<_, anyhow::Error>(CidrSubnet::from_v6_prefix(a.parse::<std::net::Ipv6Addr>()?.octets(), n));
    let mut may: Vec<GeneralSubtree> = ZONES.iter().map(|z| GeneralSubtree::DnsName((*z).into())).collect();
    for (a, n) in [([10, 0, 0, 0], 8), ([172, 16, 0, 0], 12), ([192, 168, 0, 0], 16), ([169, 254, 0, 0], 16), ([100, 64, 0, 0], 10)] {
        may.push(GeneralSubtree::IpAddress(CidrSubnet::from_v4_prefix(a, n)));
    }
    may.push(GeneralSubtree::IpAddress(v6("fc00::", 7)?));
    p.name_constraints = Some(NameConstraints { permitted_subtrees: may, excluded_subtrees: vec![] });
    Ok(p)
}
fn new_authority() -> Result<Pair> {
    let key = KeyPair::generate()?;
    let id = common::seal::hex(&common::seal::random::<3>()?);
    let cert = authority_params(&id)?.self_signed(&key)?;
    Ok(Pair { cert: cert.pem(), key: key.serialize_pem(), names: vec![id], from: 0, until: 0 })
}
fn sign(ca: &Pair, names: &[String], now: i64) -> Result<Pair> {
    let ca_key = KeyPair::from_pem(&ca.key)?;
    let issuer = Issuer::new(authority_params(ca.names.first().context("the authority has no name")?)?, ca_key);
    let key = KeyPair::generate()?;
    let mut p = CertificateParams::default();
    p.distinguished_name = DistinguishedName::new();
    p.distinguished_name.push(DnType::CommonName, names[0].clone());
    p.subject_alt_names = names.iter().map(|n| Ok(match n.parse::<IpAddr>() { Ok(ip) => SanType::IpAddress(ip), Err(_) => SanType::DnsName(n.as_str().try_into()?) })).collect::<Result<_>>()?;
    p.key_usages = vec![KeyUsagePurpose::DigitalSignature];
    p.extended_key_usages = vec![ExtendedKeyUsagePurpose::ServerAuth];
    p.use_authority_key_identifier_extension = true;
    // A little into the past, for devices whose clock is behind.
    let (from, until) = (now - 2 * DAY, now + VALID - 2 * DAY);
    (p.not_before, p.not_after) = (day(from)?, day(until)?);
    let cert = p.signed_by(&key, &issuer)?;
    // The authority goes along, so that other servers can look at it.
    Ok(Pair { cert: format!("{}{}", cert.pem(), ca.cert), key: key.serialize_pem(), names: names.to_vec(), from, until })
}
/// Whether a certificate still fits this machine. The clock may have jumped since it was made.
fn fits(leaf: &Pair, names: &[String], now: i64) -> bool {
    leaf.names == names && now >= leaf.from && now < leaf.until - 30 * DAY
}
fn loaded(p: &Pair) -> Result<Arc<rustls::sign::CertifiedKey>> {
    let chain = CertificateDer::pem_slice_iter(p.cert.as_bytes()).collect::<Result<Vec<_>, _>>().map_err(|e| anyhow::anyhow!("{e:?}"))?;
    let key = PrivateKeyDer::from_pem_slice(p.key.as_bytes()).map_err(|e| anyhow::anyhow!("{e:?}"))?;
    Ok(Arc::new(rustls::sign::CertifiedKey::new(chain, rustls::crypto::ring::sign::any_supported_type(&key)?)))
}

/// What the TLS port shows at the moment.
#[derive(Default, Debug)]
pub struct Shown(RwLock<Option<Arc<rustls::sign::CertifiedKey>>>);
impl rustls::server::ResolvesServerCert for Shown {
    fn resolve(&self, _: rustls::server::ClientHello) -> Option<Arc<rustls::sign::CertifiedKey>> {
        self.0.read().unwrap_or_else(|e| e.into_inner()).clone()
    }
}
#[derive(Default)]
pub struct Tls {
    pub shown: Arc<Shown>,
    authority: RwLock<Pair>,
}
impl Tls {
    pub fn authority(&self) -> String {
        self.authority.read().unwrap_or_else(|e| e.into_inner()).cert.clone()
    }
    /// SHA-256 of the authority's certificate, as browsers and phones show it.
    pub fn fingerprint(&self) -> String {
        CertificateDer::from_pem_slice(self.authority().as_bytes()).map(|c| print(&c)).unwrap_or_default()
    }
}
pub fn print(c: &CertificateDer) -> String {
    use sha2::Digest;
    sha2::Sha256::digest(c).iter().map(|b| format!("{b:02X}")).collect::<Vec<_>>().join(":")
}
pub fn config(shown: Arc<Shown>) -> Result<Arc<rustls::ServerConfig>> {
    let mut c = rustls::ServerConfig::builder_with_provider(provider()).with_safe_default_protocol_versions()?.with_no_client_auth().with_cert_resolver(shown);
    c.alpn_protocols = vec![b"http/1.1".to_vec()];
    Ok(Arc::new(c))
}

/// Make what is missing. `true` when there is a new certificate.
pub fn refresh(app: &App, now: i64) -> Result<bool> {
    let locked = !common::seal::ready();
    let held = app.tls.authority.read().unwrap_or_else(|e| e.into_inner()).clone();
    // With locked passwords the real one cannot be read. A temporary one, never saved, takes its
    // place until the recovery key is entered.
    let mut ca = if locked { held.clone() } else { app.db.get::<Pair>("tls_authority") };
    if ca.cert.is_empty() {
        if !locked && app.db.has("tls_authority") {
            anyhow::bail!("the saved authority cannot be read");
        }
        ca = new_authority()?;
        if !locked {
            app.db.set("tls_authority", &ca)?;
        }
    }
    let (mut leaf, names) = (if locked { Pair::default() } else { app.db.get::<Pair>("tls_leaf") }, names());
    let same = held.cert == ca.cert && app.tls.shown.0.read().unwrap_or_else(|e| e.into_inner()).is_some();
    if same && (locked || fits(&leaf, &names, now)) {
        return Ok(false);
    }
    let fresh = !fits(&leaf, &names, now) || !leaf.cert.ends_with(&ca.cert);
    if fresh {
        leaf = sign(&ca, &names, now)?;
        if !locked {
            app.db.set("tls_leaf", &leaf)?;
        }
    }
    *app.tls.shown.0.write().unwrap_or_else(|e| e.into_inner()) = Some(loaded(&leaf)?);
    *app.tls.authority.write().unwrap_or_else(|e| e.into_inner()) = ca;
    Ok(!locked)
}
/// Follow new addresses, a new name and the calendar.
pub async fn keep(app: Arc<App>) {
    let mut first = true;
    loop {
        let a = app.clone();
        match tokio::task::spawn_blocking(move || refresh(&a, crate::db::now())).await {
            Ok(Ok(new)) if (new || first) && common::seal::ready() => {
                // Caddy shows the same certificate when it owns port 443.
                let p: Pair = app.db.get("tls_leaf");
                if let Err(e) = crate::helper(common::proto::Request::DashboardCert { cert: p.cert, key: p.key }).await {
                    eprintln!("could not hand the certificate on: {e:#}");
                } else {
                    first = false;
                }
            }
            Ok(Err(e)) => eprintln!("certificate: {e:#}"),
            _ => {}
        }
        // The network is often ready a moment after this program. Looking at the addresses costs next to nothing.
        let now = names();
        for _ in 0..15 {
            tokio::time::sleep(std::time::Duration::from_secs(2)).await;
            if names() != now {
                break;
            }
        }
    }
}

/// Look at the certificate of another server without trusting it, so that a person can compare it.
#[derive(Debug)]
struct Look(Arc<rustls::crypto::CryptoProvider>);
impl rustls::client::danger::ServerCertVerifier for Look {
    fn verify_server_cert(&self, _: &CertificateDer, _: &[CertificateDer], _: &rustls::pki_types::ServerName, _: &[u8], _: rustls::pki_types::UnixTime) -> Result<rustls::client::danger::ServerCertVerified, rustls::Error> {
        Ok(rustls::client::danger::ServerCertVerified::assertion())
    }
    fn verify_tls12_signature(&self, m: &[u8], c: &CertificateDer, d: &rustls::DigitallySignedStruct) -> Result<rustls::client::danger::HandshakeSignatureValid, rustls::Error> {
        rustls::crypto::verify_tls12_signature(m, c, d, &self.0.signature_verification_algorithms)
    }
    fn verify_tls13_signature(&self, m: &[u8], c: &CertificateDer, d: &rustls::DigitallySignedStruct) -> Result<rustls::client::danger::HandshakeSignatureValid, rustls::Error> {
        rustls::crypto::verify_tls13_signature(m, c, d, &self.0.signature_verification_algorithms)
    }
    fn supported_verify_schemes(&self) -> Vec<rustls::SignatureScheme> {
        self.0.signature_verification_algorithms.supported_schemes()
    }
}
/// The authority that another NuvoraOS shows, as text, with its fingerprint. Nothing is sent there.
pub async fn authority_of(host: &str, port: u16) -> Result<(String, String)> {
    let p = provider();
    let c = rustls::ClientConfig::builder_with_provider(p.clone()).with_safe_default_protocol_versions()?.dangerous().with_custom_certificate_verifier(Arc::new(Look(p))).with_no_client_auth();
    let name = rustls::pki_types::ServerName::try_from(host.to_owned())?;
    let ask = async {
        let s = tokio::net::TcpStream::connect((host, port)).await?;
        let s = tokio_rustls::TlsConnector::from(Arc::new(c)).connect(name, s).await?;
        let last = s.get_ref().1.peer_certificates().and_then(|c| c.last()).context("no certificate")?.clone().into_owned();
        anyhow::Ok(last)
    };
    let c = tokio::time::timeout(std::time::Duration::from_secs(10), ask).await.context("no answer in time")??;
    let text = rcgen_pem(&c);
    Ok((text, print(&c)))
}
fn rcgen_pem(c: &CertificateDer) -> String {
    const T: &[u8; 64] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";
    let b: String = c.chunks(3).flat_map(|x| {
        let n = (x[0] as u32) << 16 | (*x.get(1).unwrap_or(&0) as u32) << 8 | *x.get(2).unwrap_or(&0) as u32;
        (0..4).map(move |i| if i <= x.len() { T[(n >> (18 - 6 * i) & 63) as usize] as char } else { '=' })
    }).collect();
    let lines: Vec<&str> = b.as_bytes().chunks(64).map(|l| std::str::from_utf8(l).expect("ascii")).collect();
    format!("-----BEGIN CERTIFICATE-----\n{}\n-----END CERTIFICATE-----\n", lines.join("\n"))
}

#[cfg(test)]
mod tests {
    use super::*;
    fn check(ca: &Pair, leaf: &Pair, name: &str, at: i64) -> Result<(), rustls::Error> {
        let mut roots = rustls::RootCertStore::empty();
        roots.add(CertificateDer::from_pem_slice(ca.cert.as_bytes()).unwrap()).unwrap();
        let v = rustls::client::WebPkiServerVerifier::builder_with_provider(Arc::new(roots), provider()).build().unwrap();
        let c = loaded(leaf).unwrap();
        use rustls::client::danger::ServerCertVerifier;
        v.verify_server_cert(&c.cert[0], &c.cert[1..], &name.to_owned().try_into().unwrap(), &[], rustls::pki_types::UnixTime::since_unix_epoch(std::time::Duration::from_secs(at as u64))).map(drop)
    }
    #[test]
    fn the_authority_signs_only_for_this_house() {
        let (ca, t) = (new_authority().unwrap(), 1_800_000_000);
        let n = |s: &[&str]| s.iter().map(|s| (*s).to_owned()).collect::<Vec<_>>();
        let good = sign(&ca, &n(&["nuvora.local", "192.168.1.50", "fd00::5"]), t).unwrap();
        for x in ["nuvora.local", "192.168.1.50", "fd00::5"] {
            check(&ca, &good, x, t).unwrap();
        }
        assert!(check(&ca, &good, "other.local", t).is_err());
        assert!(check(&ca, &good, "nuvora.local", t + VALID).is_err());
        assert!(check(&new_authority().unwrap(), &good, "nuvora.local", t).is_err());
        // Even a stolen key makes nothing for the internet that a browser accepts.
        for x in ["bank.example.com", "8.8.8.8", "2606:4700::1"] {
            assert!(check(&ca, &sign(&ca, &n(&[x]), t).unwrap(), x, t).is_err(), "{x}");
        }
    }
    #[test]
    fn a_new_certificate_when_the_address_or_the_clock_changes() {
        let (ca, t) = (new_authority().unwrap(), 1_800_000_000);
        let n = vec!["nuvora.local".to_owned()];
        let l = sign(&ca, &n, t).unwrap();
        assert!(fits(&l, &n, t) && fits(&l, &n, t + 300 * DAY));
        // Made with a clock in the past, or in the future.
        assert!(!fits(&l, &n, t + 380 * DAY) && !fits(&l, &n, t - 30 * DAY));
        assert!(!fits(&l, &["nuvora.local".into(), "10.0.0.2".into()], t));
    }
    #[test]
    fn text_form_of_a_certificate() {
        let ca = new_authority().unwrap();
        let c = CertificateDer::from_pem_slice(ca.cert.as_bytes()).unwrap();
        assert_eq!(rcgen_pem(&c).replace('\n', ""), ca.cert.replace(['\n', '\r'], ""));
    }
}
