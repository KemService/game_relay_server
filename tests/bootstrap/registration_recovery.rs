use std::{
    fs,
    io::{Read, Write},
    net::{Ipv4Addr, SocketAddr, TcpListener, TcpStream},
    path::{Path, PathBuf},
    sync::{
        Arc,
        atomic::{AtomicBool, Ordering},
    },
    thread,
    time::Duration,
};

use rustls::{
    ServerConfig, ServerConnection, StreamOwned,
    pki_types::{CertificateDer, PrivateKeyDer, PrivatePkcs8KeyDer},
};
use serde_json::json;
use tempfile::tempdir;

use super::support::{RunningRelay, relay};

const VERIFICATION_CODE: &str = "AAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAA";
const SERVER_SECRET: &str = "BBBBBBBBBBBBBBBBBBBBBBBBBBBBBBBBBBBBBBBBBBB";

fn install_rustls_provider() {
    static INSTALLED: std::sync::Once = std::sync::Once::new();
    INSTALLED.call_once(|| {
        rustls::crypto::aws_lc_rs::default_provider()
            .install_default()
            .expect("install rustls crypto provider");
    });
}

fn write_test_tls_material(directory: &Path) -> (Vec<u8>, Vec<u8>, PathBuf) {
    let certificate = rcgen::generate_simple_self_signed(vec!["127.0.0.1".into(), "localhost".into()])
        .expect("generate test certificate");
    let ca_path = directory.join("ca.crt");
    fs::write(&ca_path, certificate.cert.pem()).expect("write trust anchor");
    (
        certificate.cert.der().to_vec(),
        certificate.key_pair.serialize_der(),
        ca_path,
    )
}

fn spawn_matchmaking_mock(
    register_happened: Arc<AtomicBool>,
    enrollment_path: PathBuf,
    abandoned: Arc<AtomicBool>,
    certificate_der: Vec<u8>,
    key_der: Vec<u8>,
) -> SocketAddr {
    install_rustls_provider();
    let config = Arc::new(
        ServerConfig::builder_with_provider(Arc::new(
            rustls::crypto::aws_lc_rs::default_provider(),
        ))
        .with_safe_default_protocol_versions()
        .expect("TLS protocol versions")
        .with_no_client_auth()
        .with_single_cert(
            vec![CertificateDer::from(certificate_der)],
            PrivateKeyDer::Pkcs8(PrivatePkcs8KeyDer::from(key_der)),
        )
        .expect("build mock TLS config"),
    );
    let listener = TcpListener::bind((Ipv4Addr::LOCALHOST, 0)).expect("bind matchmaking mock");
    let address = listener.local_addr().expect("read mock address");
    thread::spawn(move || {
        for stream in listener.incoming() {
            let Ok(stream) = stream else {
                continue;
            };
            let config = Arc::clone(&config);
            let register_happened = Arc::clone(&register_happened);
            let enrollment_path = enrollment_path.clone();
            let abandoned = Arc::clone(&abandoned);
            thread::spawn(move || {
                serve_mock_request(
                    stream,
                    config,
                    register_happened,
                    enrollment_path,
                    abandoned,
                );
            });
        }
    });
    address
}

fn serve_mock_request(
    stream: TcpStream,
    config: Arc<ServerConfig>,
    register_happened: Arc<AtomicBool>,
    enrollment_path: PathBuf,
    abandoned: Arc<AtomicBool>,
) {
    let _ = stream.set_read_timeout(Some(Duration::from_secs(5)));
    let Ok(connection) = ServerConnection::new(config) else {
        return;
    };
    let mut tls = StreamOwned::new(connection, stream);
    let mut request = Vec::new();
    let mut buffer = [0; 1024];
    loop {
        match tls.read(&mut buffer) {
            Ok(0) => break,
            Ok(read) => {
                request.extend_from_slice(&buffer[..read]);
                if request.windows(4).any(|window| window == b"\r\n\r\n") {
                    break;
                }
            }
            Err(_) => return,
        }
    }
    let request = String::from_utf8_lossy(&request);
    let (status, reason) = if request.starts_with("POST /api/internal/servers/online ") {
        (401, "Unauthorized")
    } else if request.starts_with("POST /api/internal/servers/register ") {
        if let Ok(bytes) = fs::read(&enrollment_path)
            && let Ok(enrollment) = serde_json::from_slice::<serde_json::Value>(&bytes)
            && enrollment["server_secret"].is_null()
            && enrollment["submitted"] == false
            && enrollment["verification_code"].as_str() == Some(VERIFICATION_CODE)
        {
            abandoned.store(true, Ordering::Release);
        }
        register_happened.store(true, Ordering::Release);
        (201, "Created")
    } else {
        (404, "Not Found")
    };
    let response =
        format!("HTTP/1.1 {status} {reason}\r\nContent-Length: 0\r\nConnection: close\r\n\r\n");
    let _ = tls.write_all(response.as_bytes());
    let _ = tls.flush();
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn reregisters_after_matchmaking_rejects_stored_secret() {
    install_rustls_provider();
    let register_happened = Arc::new(AtomicBool::new(false));
    let abandoned = Arc::new(AtomicBool::new(false));
    let tls_directory = tempdir().expect("create TLS directory");
    let (certificate_der, key_der, ca_path) = write_test_tls_material(tls_directory.path());

    let data = tempdir().expect("create test state directory");
    let enrollment_path = data.path().join("matchmaking_enrollment.json");
    fs::write(
        &enrollment_path,
        serde_json::to_vec(&json!({
            "verification_code": VERIFICATION_CODE,
            "server_secret": SERVER_SECRET,
            "submitted": true,
        }))
        .expect("serialize enrollment"),
    )
    .expect("seed enrollment");

    let mock = spawn_matchmaking_mock(
        Arc::clone(&register_happened),
        enrollment_path.clone(),
        Arc::clone(&abandoned),
        certificate_der,
        key_der,
    );
    let deadline = std::time::Instant::now() + Duration::from_secs(2);
    while TcpStream::connect_timeout(&mock, Duration::from_millis(50)).is_err() {
        assert!(
            std::time::Instant::now() < deadline,
            "matchmaking mock did not listen"
        );
        thread::sleep(Duration::from_millis(10));
    }
    let base = format!("https://127.0.0.1:{port}", port = mock.port());

    let _server = RunningRelay::start(
        relay(data.path())
            .env("MATCHMAKING_ENABLED", "true")
            .env("CLIENT_HOST", "127.0.0.1")
            .env("CLIENT_PORT", "7778")
            .env("CONTROL_URL", "https://relay-control.test")
            .env("MM_CA_CERT_PATH", ca_path)
            .env(
                "MM_SERVERS_REGISTER_URL",
                format!("{base}/api/internal/servers/register"),
            )
            .env(
                "MM_SERVERS_ONLINE_URL",
                format!("{base}/api/internal/servers/online"),
            )
            .env(
                "MM_SERVERS_OFFLINE_URL",
                format!("{base}/api/internal/servers/offline"),
            )
            .env(
                "MM_SERVERS_DEREGISTER_URL",
                format!("{base}/api/internal/servers/deregister"),
            )
            .env("MM_REGISTRATION_KEY", format!("mm_reg_{}", "A".repeat(43)))
            .env("REGISTER_RETRY_MAX", "0"),
    );

    let deadline = std::time::Instant::now() + Duration::from_secs(10);
    loop {
        let enrollment: serde_json::Value =
            serde_json::from_slice(&fs::read(&enrollment_path).expect("read enrollment"))
                .expect("parse enrollment");
        if abandoned.load(Ordering::Acquire)
            && register_happened.load(Ordering::Acquire)
            && enrollment["submitted"] == true
            && enrollment["server_secret"].is_null()
            && enrollment["verification_code"].as_str() == Some(VERIFICATION_CODE)
        {
            return;
        }
        assert!(
            std::time::Instant::now() < deadline,
            "enrollment recovery did not finish: {enrollment}"
        );
        tokio::time::sleep(Duration::from_millis(50)).await;
    }
}