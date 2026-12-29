//! Pure-Rust TLS 1.3 (mTLS) identity, minimal Ed25519 X.509 DER codec,
//! public-key pinning verifiers, and `tls-exporter` pairing proofs.
#![allow(dead_code, deprecated)]

use anyhow::{Context, Result, bail, ensure};
use ed25519_dalek::{Signature, Signer, SigningKey, VerifyingKey};
use hmac::{Hmac, Mac};
use rustls::{
    ClientConfig, DigitallySignedStruct, Error as TlsError, ServerConfig, SignatureScheme,
    client::danger::{HandshakeSignatureValid, ServerCertVerified, ServerCertVerifier},
    crypto::{CryptoProvider, ring::default_provider, verify_tls13_signature},
    pki_types::{CertificateDer, PrivateKeyDer, PrivatePkcs8KeyDer, ServerName, UnixTime},
    server::danger::{ClientCertVerified, ClientCertVerifier},
};
use sha2::{Digest, Sha256};
use std::{
    collections::HashSet,
    fs, io,
    path::Path,
    sync::{Arc, Mutex, RwLock},
};
use zeroize::Zeroizing;

pub const PAIR_EXPORTER_LABEL: &[u8] = b"EXPORTER-clim-remote-pair-v1";
/// ASN.1 DER prefix for OID 1.3.101.112 (id-Ed25519) AlgorithmIdentifier.
const ED25519_ALG_ID: &[u8] = &[0x30, 0x05, 0x06, 0x03, 0x2b, 0x65, 0x70];

type HmacSha256 = Hmac<Sha256>;

pub fn pubkey_fingerprint_hex(pk: &[u8; 32]) -> String {
    let digest = Sha256::digest(pk);
    let mut out = String::with_capacity(64);
    for b in digest {
        use std::fmt::Write;
        let _ = write!(out, "{b:02x}");
    }
    out
}

pub fn pubkey_fingerprint_short(pk: &[u8; 32]) -> String {
    pubkey_fingerprint_hex(pk)[..16].to_owned()
}

pub fn ct_eq(a: &[u8], b: &[u8]) -> bool {
    if a.len() != b.len() {
        return false;
    }
    let mut diff = 0u8;
    for (x, y) in a.iter().zip(b.iter()) {
        diff |= x ^ y;
    }
    diff == 0
}

pub fn write_secret_file(path: &Path, bytes: &[u8]) -> Result<()> {
    if let Some(parent) = path.parent() {
        fs::create_dir_all(parent)?;
        restrict_dir_permissions(parent)?;
    }
    let tmp = path.with_extension("tmp");
    fs::write(&tmp, bytes)?;
    restrict_file_permissions(&tmp)?;
    if path.exists() {
        fs::remove_file(path)?;
    }
    fs::rename(&tmp, path)?;
    restrict_file_permissions(path)?;
    Ok(())
}

#[cfg(unix)]
pub fn restrict_dir_permissions(path: &Path) -> Result<()> {
    use std::os::unix::fs::PermissionsExt;
    fs::set_permissions(path, fs::Permissions::from_mode(0o700))?;
    Ok(())
}

#[cfg(unix)]
pub fn restrict_file_permissions(path: &Path) -> Result<()> {
    use std::os::unix::fs::PermissionsExt;
    fs::set_permissions(path, fs::Permissions::from_mode(0o600))?;
    Ok(())
}

#[cfg(windows)]
pub fn restrict_dir_permissions(path: &Path) -> Result<()> {
    set_current_user_only_dacl(path, true)
}

#[cfg(windows)]
pub fn restrict_file_permissions(path: &Path) -> Result<()> {
    set_current_user_only_dacl(path, false)
}

#[cfg(windows)]
fn set_current_user_only_dacl(path: &Path, is_dir: bool) -> Result<()> {
    use std::{
        os::windows::{
            ffi::OsStrExt,
            io::{FromRawHandle, OwnedHandle},
        },
        ptr,
    };
    use windows_sys::Win32::{
        Foundation::LocalFree,
        Security::{
            ACL,
            Authorization::{
                ConvertSidToStringSidW, ConvertStringSecurityDescriptorToSecurityDescriptorW,
                SDDL_REVISION_1, SE_FILE_OBJECT, SetNamedSecurityInfoW,
            },
            DACL_SECURITY_INFORMATION, GetSecurityDescriptorDacl, GetTokenInformation,
            PROTECTED_DACL_SECURITY_INFORMATION, PSECURITY_DESCRIPTOR, TOKEN_QUERY, TOKEN_USER,
            TokenUser,
        },
        System::Threading::{GetCurrentProcess, OpenProcessToken},
    };

    let mut token = ptr::null_mut();
    // SAFETY: querying current process token.
    if unsafe { OpenProcessToken(GetCurrentProcess(), TOKEN_QUERY, &mut token) } == 0 {
        return Err(io::Error::last_os_error().into());
    }
    let _token = unsafe { OwnedHandle::from_raw_handle(token) };
    let mut needed = 0u32;
    unsafe {
        GetTokenInformation(token, TokenUser, ptr::null_mut(), 0, &mut needed);
    }
    ensure!(needed > 0, "GetTokenInformation returned 0 bytes");
    let mut buf = vec![0u64; (needed as usize).div_ceil(8)];
    if unsafe {
        GetTokenInformation(
            token,
            TokenUser,
            buf.as_mut_ptr().cast(),
            needed,
            &mut needed,
        )
    } == 0
    {
        return Err(io::Error::last_os_error().into());
    }
    let sid = unsafe { (*(buf.as_ptr().cast::<TOKEN_USER>())).User.Sid };
    let mut sid_str: *mut u16 = ptr::null_mut();
    if unsafe { ConvertSidToStringSidW(sid, &mut sid_str) } == 0 || sid_str.is_null() {
        return Err(io::Error::last_os_error().into());
    }
    let mut len = 0usize;
    unsafe {
        while *sid_str.add(len) != 0 {
            len += 1;
        }
    }
    let sid_text = String::from_utf16_lossy(unsafe { std::slice::from_raw_parts(sid_str, len) });
    unsafe { LocalFree(sid_str.cast()) };

    let ace_flags = if is_dir { "OICI" } else { "" };
    let sddl_str = format!("D:P(A;{ace_flags};FA;;;{sid_text})");
    let sddl: Vec<u16> = std::ffi::OsStr::new(&sddl_str)
        .encode_wide()
        .chain(std::iter::once(0))
        .collect();
    let mut sd: PSECURITY_DESCRIPTOR = ptr::null_mut();
    if unsafe {
        ConvertStringSecurityDescriptorToSecurityDescriptorW(
            sddl.as_ptr(),
            SDDL_REVISION_1,
            &mut sd,
            ptr::null_mut(),
        )
    } == 0
        || sd.is_null()
    {
        return Err(io::Error::last_os_error().into());
    }
    struct SdGuard(PSECURITY_DESCRIPTOR);
    impl Drop for SdGuard {
        fn drop(&mut self) {
            unsafe { LocalFree(self.0) };
        }
    }
    let _sd = SdGuard(sd);
    let mut present = 0;
    let mut defaulted = 0;
    let mut dacl: *mut ACL = ptr::null_mut();
    if unsafe { GetSecurityDescriptorDacl(sd, &mut present, &mut dacl, &mut defaulted) } == 0 {
        return Err(io::Error::last_os_error().into());
    }
    let mut path_w: Vec<u16> = path
        .as_os_str()
        .encode_wide()
        .chain(std::iter::once(0))
        .collect();
    let err = unsafe {
        SetNamedSecurityInfoW(
            path_w.as_mut_ptr(),
            SE_FILE_OBJECT,
            DACL_SECURITY_INFORMATION | PROTECTED_DACL_SECURITY_INFORMATION,
            ptr::null_mut(),
            ptr::null_mut(),
            dacl,
            ptr::null(),
        )
    };
    if err != 0 {
        return Err(io::Error::from_raw_os_error(err as i32).into());
    }
    Ok(())
}

// --- Minimal ASN.1 DER encoder ---

fn der_len(len: usize, out: &mut Vec<u8>) {
    if len < 0x80 {
        out.push(len as u8);
    } else if len <= 0xff {
        out.push(0x81);
        out.push(len as u8);
    } else if len <= 0xffff {
        out.push(0x82);
        out.extend_from_slice(&(len as u16).to_be_bytes());
    } else {
        let be = (len as u32).to_be_bytes();
        let start = be.iter().position(|&b| b != 0).unwrap_or(3);
        out.push(0x80 | ((4 - start) as u8));
        out.extend_from_slice(&be[start..]);
    }
}

fn der_tlv(tag: u8, value: &[u8]) -> Vec<u8> {
    let mut out = Vec::with_capacity(value.len() + 6);
    out.push(tag);
    der_len(value.len(), &mut out);
    out.extend_from_slice(value);
    out
}

fn der_seq(parts: &[Vec<u8>]) -> Vec<u8> {
    let body: Vec<u8> = parts.iter().flat_map(|p| p.iter().copied()).collect();
    der_tlv(0x30, &body)
}

fn der_set(parts: &[Vec<u8>]) -> Vec<u8> {
    let body: Vec<u8> = parts.iter().flat_map(|p| p.iter().copied()).collect();
    der_tlv(0x31, &body)
}

fn der_bit_string(bytes: &[u8]) -> Vec<u8> {
    let mut body = Vec::with_capacity(bytes.len() + 1);
    body.push(0); // 0 unused bits
    body.extend_from_slice(bytes);
    der_tlv(0x03, &body)
}

fn der_pkcs8_ed25519(seed: &[u8; 32]) -> Zeroizing<Vec<u8>> {
    let inner = der_tlv(0x04, seed);
    let outer = der_tlv(0x04, &inner);
    let seq = der_seq(&[der_tlv(0x02, &[0x00]), ED25519_ALG_ID.to_vec(), outer]);
    Zeroizing::new(seq)
}

fn build_self_signed_ed25519_cert(signing_key: &SigningKey) -> Vec<u8> {
    let pk = signing_key.verifying_key().to_bytes();
    let mut serial = Sha256::digest(pk)[..16].to_vec();
    serial[0] &= 0x7f; // positive integer
    if serial[0] == 0 {
        serial[0] = 1;
    }
    let version = der_tlv(0xa0, &der_tlv(0x02, &[0x02])); // v3
    let serial = der_tlv(0x02, &serial);
    let sig_alg = ED25519_ALG_ID.to_vec();
    let cn_attr = der_seq(&[
        der_tlv(0x06, &[0x55, 0x04, 0x03]), // CN OID 2.5.4.3
        der_tlv(0x0c, b"clim-remote"),
    ]);
    let name = der_seq(&[der_set(&[cn_attr])]);
    let validity = der_seq(&[
        der_tlv(0x17, b"240101000000Z"),   // UTCTime
        der_tlv(0x18, b"20991231235959Z"), // GeneralizedTime
    ]);
    let spki = der_seq(&[ED25519_ALG_ID.to_vec(), der_bit_string(&pk)]);
    let tbs = der_seq(&[
        version,
        serial,
        sig_alg.clone(),
        name.clone(),
        validity,
        name,
        spki,
    ]);
    let sig = signing_key.sign(&tbs);
    der_seq(&[tbs, sig_alg, der_bit_string(&sig.to_bytes())])
}

// --- Minimal ASN.1 DER decoder for Ed25519 self-signed certs ---

type Tlv<'a> = (u8, &'a [u8], &'a [u8], &'a [u8]);

fn read_tlv(input: &[u8]) -> Result<Tlv<'_>> {
    let (&tag, rest) = input.split_first().context("truncated DER tag")?;
    let (&len_b, rest) = rest.split_first().context("truncated DER length")?;
    let (len, rest) = if len_b < 0x80 {
        (len_b as usize, rest)
    } else {
        let count = (len_b & 0x7f) as usize;
        ensure!(
            count > 0 && count <= 4 && rest.len() >= count,
            "invalid DER length"
        );
        let mut len = 0usize;
        for &b in &rest[..count] {
            len = (len << 8) | (b as usize);
        }
        (len, &rest[count..])
    };
    ensure!(rest.len() >= len, "truncated DER value");
    let header_len = input.len() - rest.len();
    let raw = &input[..header_len + len];
    let val = &rest[..len];
    let tail = &rest[len..];
    Ok((tag, val, raw, tail))
}

pub fn extract_and_verify_ed25519_cert(cert_der: &[u8]) -> Result<[u8; 32]> {
    let (tag, cert_body, _, tail) = read_tlv(cert_der)?;
    ensure!(
        tag == 0x30 && tail.is_empty(),
        "certificate must be a single DER SEQUENCE"
    );

    let (tbs_tag, tbs_body, tbs_raw, rest) = read_tlv(cert_body)?;
    ensure!(tbs_tag == 0x30, "TBSCertificate must be SEQUENCE");
    let (_, _, sig_alg_raw, rest) = read_tlv(rest)?;
    ensure!(
        sig_alg_raw == ED25519_ALG_ID,
        "unsupported certificate signature algorithm"
    );
    let (sig_tag, sig_bits, _, rest) = read_tlv(rest)?;
    ensure!(
        sig_tag == 0x03 && rest.is_empty(),
        "invalid signature BIT STRING"
    );
    ensure!(
        sig_bits.len() == 65 && sig_bits[0] == 0,
        "invalid Ed25519 signature length"
    );
    let sig_bytes: [u8; 64] = sig_bits[1..].try_into().unwrap();

    // Parse TBSCertificate fields to extract SubjectPublicKeyInfo.
    let mut cur = tbs_body;
    // Optional explicit [0] version
    if cur.first() == Some(&0xa0) {
        let (_, _, _, next) = read_tlv(cur)?;
        cur = next;
    }
    // serialNumber, signature, issuer, validity, subject
    for _ in 0..5 {
        let (_, _, _, next) = read_tlv(cur)?;
        cur = next;
    }
    let (spki_tag, spki_body, _, _) = read_tlv(cur)?;
    ensure!(spki_tag == 0x30, "SubjectPublicKeyInfo must be SEQUENCE");
    let (_, _, spki_alg_raw, spki_rest) = read_tlv(spki_body)?;
    ensure!(
        spki_alg_raw == ED25519_ALG_ID,
        "unsupported SPKI algorithm (expected Ed25519)"
    );
    let (pk_tag, pk_bits, _, spki_tail) = read_tlv(spki_rest)?;
    ensure!(
        pk_tag == 0x03 && spki_tail.is_empty(),
        "invalid SPKI BIT STRING"
    );
    ensure!(
        pk_bits.len() == 33 && pk_bits[0] == 0,
        "invalid Ed25519 public key length"
    );
    let pk_bytes: [u8; 32] = pk_bits[1..].try_into().unwrap();

    let vk = VerifyingKey::from_bytes(&pk_bytes).context("invalid Ed25519 public key")?;
    let sig = Signature::from_bytes(&sig_bytes);
    vk.verify_strict(tbs_raw, &sig)
        .context("certificate self-signature verification failed")?;
    Ok(pk_bytes)
}

#[derive(Clone)]
pub struct IdentityKey {
    seed: Zeroizing<[u8; 32]>,
    pub public_key: [u8; 32],
}

impl IdentityKey {
    pub fn generate() -> Self {
        let mut seed = Zeroizing::new([0u8; 32]);
        seed[..16].copy_from_slice(uuid::Uuid::new_v4().as_bytes());
        seed[16..].copy_from_slice(uuid::Uuid::new_v4().as_bytes());
        let sk = SigningKey::from_bytes(&seed);
        let public_key = sk.verifying_key().to_bytes();
        Self { seed, public_key }
    }

    pub fn load_or_create(path: &Path) -> Result<Self> {
        if path.exists() {
            let bytes = Zeroizing::new(fs::read(path)?);
            ensure!(bytes.len() == 32, "identity.key must be exactly 32 bytes");
            let mut seed = Zeroizing::new([0u8; 32]);
            seed.copy_from_slice(&bytes);
            let sk = SigningKey::from_bytes(&seed);
            let public_key = sk.verifying_key().to_bytes();
            return Ok(Self { seed, public_key });
        }
        let id = Self::generate();
        write_secret_file(path, &*id.seed)?;
        Ok(id)
    }

    pub fn fingerprint_hex(&self) -> String {
        pubkey_fingerprint_hex(&self.public_key)
    }

    pub fn fingerprint_short(&self) -> String {
        pubkey_fingerprint_short(&self.public_key)
    }

    pub fn cert_and_key(&self) -> (Vec<CertificateDer<'static>>, PrivateKeyDer<'static>) {
        let sk = SigningKey::from_bytes(&self.seed);
        let cert = CertificateDer::from(build_self_signed_ed25519_cert(&sk));
        let pkcs8 = der_pkcs8_ed25519(&self.seed);
        let key = PrivateKeyDer::Pkcs8(PrivatePkcs8KeyDer::from(pkcs8.to_vec()));
        (vec![cert], key)
    }
}

fn provider() -> Arc<CryptoProvider> {
    Arc::new(default_provider())
}

#[derive(Debug)]
struct PinnedServerVerifier {
    expected_pk: Option<[u8; 32]>,
    expected_fp_hex: Option<String>,
    observed_pk: Arc<Mutex<Option<[u8; 32]>>>,
    provider: Arc<CryptoProvider>,
}

impl ServerCertVerifier for PinnedServerVerifier {
    fn verify_server_cert(
        &self,
        end_entity: &CertificateDer<'_>,
        _intermediates: &[CertificateDer<'_>],
        _server_name: &ServerName<'_>,
        _ocsp_response: &[u8],
        _now: UnixTime,
    ) -> Result<ServerCertVerified, TlsError> {
        let pk = extract_and_verify_ed25519_cert(end_entity.as_ref())
            .map_err(|e| TlsError::General(e.to_string()))?;
        if let Some(expected) = self.expected_pk
            && !ct_eq(&pk, &expected)
        {
            return Err(TlsError::General("server public key mismatch".into()));
        }
        if let Some(ref fp) = self.expected_fp_hex
            && !ct_eq(
                pubkey_fingerprint_hex(&pk).as_bytes(),
                fp.to_ascii_lowercase().as_bytes(),
            )
        {
            return Err(TlsError::General("server fingerprint mismatch".into()));
        }
        *self.observed_pk.lock().unwrap_or_else(|e| e.into_inner()) = Some(pk);
        Ok(ServerCertVerified::assertion())
    }

    fn verify_tls12_signature(
        &self,
        _message: &[u8],
        _cert: &CertificateDer<'_>,
        _dss: &DigitallySignedStruct,
    ) -> Result<HandshakeSignatureValid, TlsError> {
        Err(TlsError::General("TLS 1.2 disabled".into()))
    }

    fn verify_tls13_signature(
        &self,
        message: &[u8],
        cert: &CertificateDer<'_>,
        dss: &DigitallySignedStruct,
    ) -> Result<HandshakeSignatureValid, TlsError> {
        verify_tls13_signature(
            message,
            cert,
            dss,
            &self.provider.signature_verification_algorithms,
        )
    }

    fn supported_verify_schemes(&self) -> Vec<SignatureScheme> {
        vec![SignatureScheme::ED25519]
    }
}

#[derive(Debug)]
struct PinnedClientVerifier {
    authorized: Arc<RwLock<HashSet<[u8; 32]>>>,
    allow_unpaired: bool,
    provider: Arc<CryptoProvider>,
}

impl ClientCertVerifier for PinnedClientVerifier {
    fn root_hint_subjects(&self) -> &[rustls::DistinguishedName] {
        &[]
    }

    fn verify_client_cert(
        &self,
        end_entity: &CertificateDer<'_>,
        _intermediates: &[CertificateDer<'_>],
        _now: UnixTime,
    ) -> Result<ClientCertVerified, TlsError> {
        let pk = extract_and_verify_ed25519_cert(end_entity.as_ref())
            .map_err(|e| TlsError::General(e.to_string()))?;
        if self.allow_unpaired {
            return Ok(ClientCertVerified::assertion());
        }
        let ok = self
            .authorized
            .read()
            .unwrap_or_else(|e| e.into_inner())
            .contains(&pk);
        if ok {
            Ok(ClientCertVerified::assertion())
        } else {
            Err(TlsError::General("client public key not authorized".into()))
        }
    }

    fn verify_tls12_signature(
        &self,
        _message: &[u8],
        _cert: &CertificateDer<'_>,
        _dss: &DigitallySignedStruct,
    ) -> Result<HandshakeSignatureValid, TlsError> {
        Err(TlsError::General("TLS 1.2 disabled".into()))
    }

    fn verify_tls13_signature(
        &self,
        message: &[u8],
        cert: &CertificateDer<'_>,
        dss: &DigitallySignedStruct,
    ) -> Result<HandshakeSignatureValid, TlsError> {
        verify_tls13_signature(
            message,
            cert,
            dss,
            &self.provider.signature_verification_algorithms,
        )
    }

    fn supported_verify_schemes(&self) -> Vec<SignatureScheme> {
        vec![SignatureScheme::ED25519]
    }
}

pub fn build_server_config(
    identity: &IdentityKey,
    authorized: Arc<RwLock<HashSet<[u8; 32]>>>,
    allow_unpaired: bool,
) -> Result<Arc<ServerConfig>> {
    let (certs, key) = identity.cert_and_key();
    let verifier = Arc::new(PinnedClientVerifier {
        authorized,
        allow_unpaired,
        provider: provider(),
    });
    let cfg = ServerConfig::builder_with_provider(provider())
        .with_protocol_versions(&[&rustls::version::TLS13])?
        .with_client_cert_verifier(verifier)
        .with_single_cert(certs, key)?;
    Ok(Arc::new(cfg))
}

pub type ObservedPeerKey = Arc<Mutex<Option<[u8; 32]>>>;

pub fn build_client_config(
    identity: &IdentityKey,
    expected_pk: Option<[u8; 32]>,
    expected_fp_hex: Option<String>,
) -> Result<(Arc<ClientConfig>, ObservedPeerKey)> {
    let (certs, key) = identity.cert_and_key();
    let observed = Arc::new(Mutex::new(None));
    let verifier = Arc::new(PinnedServerVerifier {
        expected_pk,
        expected_fp_hex,
        observed_pk: observed.clone(),
        provider: provider(),
    });
    let cfg = ClientConfig::builder_with_provider(provider())
        .with_protocol_versions(&[&rustls::version::TLS13])?
        .dangerous()
        .with_custom_certificate_verifier(verifier)
        .with_client_auth_cert(certs, key)?;
    Ok((Arc::new(cfg), observed))
}

pub fn server_name() -> ServerName<'static> {
    ServerName::try_from("clim-remote.local").expect("static server name")
}

pub fn peer_public_key_from_certs(certs: &[CertificateDer<'_>]) -> Result<[u8; 32]> {
    let first = certs.first().context("peer presented no certificate")?;
    extract_and_verify_ed25519_cert(first.as_ref())
}

pub fn export_ekm_server(conn: &rustls::ServerConnection) -> Result<[u8; 32]> {
    let mut ekm = [0u8; 32];
    conn.export_keying_material(&mut ekm, PAIR_EXPORTER_LABEL, Some(b""))
        .map_err(|e| anyhow::anyhow!("tls exporter failed: {e}"))?;
    Ok(ekm)
}

pub fn export_ekm_client(conn: &rustls::ClientConnection) -> Result<[u8; 32]> {
    let mut ekm = [0u8; 32];
    conn.export_keying_material(&mut ekm, PAIR_EXPORTER_LABEL, Some(b""))
        .map_err(|e| anyhow::anyhow!("tls exporter failed: {e}"))?;
    Ok(ekm)
}

pub fn compute_pair_proof(
    code: &str,
    ekm: &[u8; 32],
    host_pk: &[u8; 32],
    client_pk: &[u8; 32],
) -> [u8; 32] {
    let mut mac = HmacSha256::new_from_slice(code.as_bytes()).expect("HMAC accepts any key size");
    mac.update(ekm);
    mac.update(host_pk);
    mac.update(client_pk);
    mac.finalize().into_bytes().into()
}

pub fn verify_pair_proof(
    code: &str,
    ekm: &[u8; 32],
    host_pk: &[u8; 32],
    client_pk: &[u8; 32],
    proof: &[u8; 32],
) -> bool {
    let expected = compute_pair_proof(code, ekm, host_pk, client_pk);
    ct_eq(&expected, proof)
}

pub fn ensure_crypto_ready() -> Result<()> {
    // Ring provider is installed explicitly on every builder; nothing global needed.
    if default_provider().cipher_suites.is_empty() {
        bail!("missing TLS 1.3 cipher suites");
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use tokio::net::{TcpListener, TcpStream};
    use tokio_rustls::{TlsAcceptor, TlsConnector};

    #[test]
    fn self_signed_ed25519_cert_roundtrips_and_detects_tampering() -> Result<()> {
        let id = IdentityKey::generate();
        let (certs, _) = id.cert_and_key();
        let pk = extract_and_verify_ed25519_cert(certs[0].as_ref())?;
        assert_eq!(pk, id.public_key);

        let mut tampered = certs[0].as_ref().to_vec();
        let last = tampered.len() - 1;
        tampered[last] ^= 0x01;
        assert!(extract_and_verify_ed25519_cert(&tampered).is_err());
        Ok(())
    }

    #[test]
    fn pair_proof_binds_ekm_and_keys() {
        let ekm1 = [1u8; 32];
        let ekm2 = [2u8; 32];
        let host = [3u8; 32];
        let client = [4u8; 32];
        let proof = compute_pair_proof("12345678", &ekm1, &host, &client);
        assert!(verify_pair_proof("12345678", &ekm1, &host, &client, &proof));
        assert!(!verify_pair_proof(
            "87654321", &ekm1, &host, &client, &proof
        ));
        // Cross-session EKM replay must fail.
        assert!(!verify_pair_proof(
            "12345678", &ekm2, &host, &client, &proof
        ));
    }

    #[tokio::test]
    async fn mtls_pins_server_and_client_keys_strictly() -> Result<()> {
        let host = IdentityKey::generate();
        let client_ok = IdentityKey::generate();
        let client_bad = IdentityKey::generate();
        let auth = Arc::new(RwLock::new(HashSet::from([client_ok.public_key])));
        let acceptor = TlsAcceptor::from(build_server_config(&host, auth, false)?);

        let listener = TcpListener::bind("127.0.0.1:0").await?;
        let addr = listener.local_addr()?;

        // 1. Authorized client + matching server pin succeeds with matching EKM.
        let (cfg, observed) = build_client_config(&client_ok, Some(host.public_key), None)?;
        let connector = TlsConnector::from(cfg);
        let server_task = tokio::spawn({
            let acceptor = acceptor.clone();
            async move {
                let (tcp, _) = listener.accept().await.unwrap();
                let tls = acceptor.accept(tcp).await?;
                let ekm = export_ekm_server(tls.get_ref().1)?;
                Ok::<_, anyhow::Error>((ekm, listener))
            }
        });
        let tcp = TcpStream::connect(addr).await?;
        let tls = connector.connect(server_name(), tcp).await?;
        let client_ekm = export_ekm_client(tls.get_ref().1)?;
        assert_eq!(*observed.lock().unwrap(), Some(host.public_key));
        let (server_ekm, listener) = server_task.await??;
        assert_eq!(client_ekm, server_ekm);

        // 2. Wrong server pin fails.
        let (bad_pin_cfg, _) = build_client_config(&client_ok, Some([9u8; 32]), None)?;
        let server_task = tokio::spawn({
            let acceptor = acceptor.clone();
            async move {
                let (tcp, _) = listener.accept().await.unwrap();
                let res = acceptor.accept(tcp).await;
                (res.is_ok(), listener)
            }
        });
        let tcp = TcpStream::connect(addr).await?;
        assert!(
            TlsConnector::from(bad_pin_cfg)
                .connect(server_name(), tcp)
                .await
                .is_err()
        );
        let (srv_ok, listener) = server_task.await?;
        assert!(!srv_ok);

        // 3. Unauthorized client key fails when allow_unpaired == false.
        let (unauth_cfg, _) = build_client_config(&client_bad, Some(host.public_key), None)?;
        let server_task = tokio::spawn(async move {
            let (tcp, _) = listener.accept().await.unwrap();
            acceptor.accept(tcp).await.is_err()
        });
        let tcp = TcpStream::connect(addr).await?;
        let _ = TlsConnector::from(unauth_cfg)
            .connect(server_name(), tcp)
            .await;
        assert!(server_task.await?);
        Ok(())
    }
}
