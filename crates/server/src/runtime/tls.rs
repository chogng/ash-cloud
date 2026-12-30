use anyhow::{Result, ensure};
use ash_cloud_auth::Pairing;
use ash_cloud_storage::digest;
use axum_server::tls_rustls::RustlsConfig;
use rcgen::{
    BasicConstraints, CertificateParams, DistinguishedName, DnType, ExtendedKeyUsagePurpose, IsCa,
    Issuer, KeyPair, KeyUsagePurpose,
};
use std::{fs, io::Write, net::Ipv4Addr, path::Path};
use time::OffsetDateTime;
pub(super) fn write_key(path: &Path, body: &str) -> Result<()> {
    let mut options = fs::OpenOptions::new();
    options.create_new(true).write(true);
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt;
        options.mode(0o600);
    }
    options.open(path)?.write_all(body.as_bytes())?;
    Ok(())
}

// A persistent, installation-specific trust root. Never modify a system trust store.
pub(super) async fn local_tls(dir: &Path, ip: Ipv4Addr) -> Result<(RustlsConfig, Pairing)> {
    let ca_path = dir.join("ash-cloud-ca.crt");
    let key_path = dir.join("ca.key");
    let key = if key_path.exists() {
        KeyPair::from_pem(&fs::read_to_string(&key_path)?)?
    } else {
        ensure!(!ca_path.exists(), "CA key missing, restore it from backup");
        let key = KeyPair::generate()?;
        write_key(&key_path, &key.serialize_pem())?;
        key
    };
    let mut root = CertificateParams::default();
    root.distinguished_name = DistinguishedName::new();
    root.distinguished_name.push(
        DnType::CommonName,
        format!("Ash Cloud Local CA {}", &digest(key.public_key_pem())[..10]),
    );
    root.is_ca = IsCa::Ca(BasicConstraints::Constrained(0));
    root.key_usages = vec![KeyUsagePurpose::KeyCertSign, KeyUsagePurpose::CrlSign];
    if !ca_path.exists() {
        fs::write(&ca_path, root.self_signed(&key)?.pem())?;
    }
    let issuer = Issuer::new(root, key);
    let mut leaf = CertificateParams::new(vec![ip.to_string()])?;
    leaf.distinguished_name = DistinguishedName::new();
    leaf.distinguished_name
        .push(DnType::CommonName, "Ash Cloud");
    leaf.extended_key_usages = vec![ExtendedKeyUsagePurpose::ServerAuth];
    leaf.key_usages = vec![KeyUsagePurpose::DigitalSignature];
    leaf.use_authority_key_identifier_extension = true;
    leaf.not_before = OffsetDateTime::now_utc() - time::Duration::days(1);
    leaf.not_after = OffsetDateTime::now_utc() + time::Duration::days(365);
    let key = KeyPair::generate()?;
    let cert = leaf.signed_by(&key, &issuer)?;
    let _ = rustls::crypto::aws_lc_rs::default_provider().install_default();
    let pairing = Pairing::new(fs::read_to_string(&ca_path)?, digest(cert.der()));
    let tls = RustlsConfig::from_der(vec![cert.der().to_vec()], key.serialize_der()).await?;
    Ok((tls, pairing))
}
