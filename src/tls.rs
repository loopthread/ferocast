use rcgen::generate_simple_self_signed;
use rustls::ServerConfig;
use rustls::pki_types::CertificateDer;
use std::fs;
use std::io::Write;
use std::path::{Path, PathBuf};
use std::sync::Arc;

pub fn default_paths(data_dir: &Path) -> (PathBuf, PathBuf) {
    let dir = data_dir.join("tls");
    (dir.join("cert.pem"), dir.join("key.pem"))
}

pub fn ensure_cert(
    cert_arg: Option<&str>,
    key_arg: Option<&str>,
    data_dir: &Path,
) -> Result<(PathBuf, PathBuf), String> {
    if let (Some(c), Some(k)) = (cert_arg, key_arg) {
        let cp = PathBuf::from(c);
        let kp = PathBuf::from(k);
        if !cp.exists() || !kp.exists() {
            return Err("cert or key file not found".into());
        }
        return Ok((cp, kp));
    }
    if cert_arg.is_some() || key_arg.is_some() {
        return Err("both --sslcert and --sslkey must be provided".into());
    }
    let (cp, kp) = default_paths(data_dir);
    if let Some(parent) = cp.parent() {
        #[cfg(unix)]
        {
            use std::os::unix::fs::{DirBuilderExt, PermissionsExt};
            let mut builder = fs::DirBuilder::new();
            builder.recursive(true).mode(0o700);
            builder.create(parent).map_err(|e| e.to_string())?;
            fs::set_permissions(parent, PermissionsExt::from_mode(0o700))
                .map_err(|e| e.to_string())?;
        }
        #[cfg(not(unix))]
        fs::create_dir_all(parent).map_err(|e| e.to_string())?;
    }
    if !cp.exists() || !kp.exists() {
        let certified =
            generate_simple_self_signed(vec!["localhost".to_string(), "127.0.0.1".to_string()])
                .map_err(|e| e.to_string())?;
        fs::write(&cp, certified.cert.pem()).map_err(|e| e.to_string())?;
        let mut options = fs::OpenOptions::new();
        options.write(true).create(true).truncate(true);
        #[cfg(unix)]
        {
            use std::os::unix::fs::OpenOptionsExt;
            options.mode(0o600);
        }
        let mut key_file = options.open(&kp).map_err(|e| e.to_string())?;
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            key_file
                .set_permissions(PermissionsExt::from_mode(0o600))
                .map_err(|e| e.to_string())?;
        }
        key_file
            .write_all(certified.key_pair.serialize_pem().as_bytes())
            .map_err(|e| e.to_string())?;
    }
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        fs::set_permissions(&kp, PermissionsExt::from_mode(0o600)).map_err(|e| e.to_string())?;
    }
    Ok((cp, kp))
}

pub fn load_config(cert_path: &Path, key_path: &Path) -> Result<Arc<ServerConfig>, String> {
    let _ = rustls::crypto::ring::default_provider().install_default();
    let cert_pem = fs::read(cert_path).map_err(|e| e.to_string())?;
    let key_pem = fs::read(key_path).map_err(|e| e.to_string())?;

    let certs: Vec<CertificateDer<'static>> = rustls_pemfile::certs(&mut &cert_pem[..])
        .collect::<Result<Vec<_>, _>>()
        .map_err(|e| e.to_string())?;

    // Accept the common PEM key formats instead of failing on a valid PKCS#1
    // or SEC1 key just because it is not PKCS#8.
    let key = if let Some(key) = rustls_pemfile::pkcs8_private_keys(&mut &key_pem[..]).next() {
        rustls::pki_types::PrivateKeyDer::Pkcs8(key.map_err(|e| e.to_string())?)
    } else if let Some(key) = rustls_pemfile::rsa_private_keys(&mut &key_pem[..]).next() {
        rustls::pki_types::PrivateKeyDer::Pkcs1(key.map_err(|e| e.to_string())?)
    } else if let Some(key) = rustls_pemfile::ec_private_keys(&mut &key_pem[..]).next() {
        rustls::pki_types::PrivateKeyDer::Sec1(key.map_err(|e| e.to_string())?)
    } else {
        return Err("no supported private key found (expected PKCS#8, PKCS#1, or SEC1 PEM)".into());
    };

    let config = ServerConfig::builder()
        .with_no_client_auth()
        .with_single_cert(certs, key)
        .map_err(|e| e.to_string())?;
    Ok(Arc::new(config))
}

#[cfg(all(test, unix))]
mod tests {
    use super::ensure_cert;
    use std::fs;
    use std::os::unix::fs::PermissionsExt;

    #[test]
    fn generated_tls_directory_and_key_are_owner_only() {
        let data_dir = tempfile::tempdir().unwrap();
        let (cert_path, key_path) = ensure_cert(None, None, data_dir.path()).unwrap();
        let tls_dir = cert_path.parent().unwrap();

        assert_eq!(
            fs::metadata(tls_dir).unwrap().permissions().mode() & 0o777,
            0o700
        );
        assert_eq!(
            fs::metadata(&key_path).unwrap().permissions().mode() & 0o777,
            0o600
        );

        fs::set_permissions(tls_dir, PermissionsExt::from_mode(0o755)).unwrap();
        fs::set_permissions(&key_path, PermissionsExt::from_mode(0o644)).unwrap();
        let (_, existing_key_path) = ensure_cert(None, None, data_dir.path()).unwrap();

        assert_eq!(existing_key_path, key_path);
        assert_eq!(
            fs::metadata(tls_dir).unwrap().permissions().mode() & 0o777,
            0o700
        );
        assert_eq!(
            fs::metadata(&key_path).unwrap().permissions().mode() & 0o777,
            0o600
        );
    }
}
