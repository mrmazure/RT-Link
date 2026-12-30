//! Liaisons chiffrées avec RT One, en `https://`.
//!
//! Derrière un serveur web, le certificat est vérifié comme dans un navigateur. RT One, lui, fabrique le sien : personne
//! ne le garantit. Il est montré une fois, accepté par la personne, puis reconnu à son empreinte.

use rustls::client::danger::{HandshakeSignatureValid, ServerCertVerified, ServerCertVerifier};
use rustls::client::WebPkiServerVerifier;
use rustls::crypto::{verify_tls12_signature, verify_tls13_signature, CryptoProvider};
use rustls::pki_types::{CertificateDer, ServerName, UnixTime};
use rustls::{ClientConfig, ClientConnection, DigitallySignedStruct, SignatureScheme};
use std::io::{ErrorKind, Read, Write};
use std::net::{Shutdown, TcpListener, TcpStream};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex, OnceLock};
use std::time::Duration;

/// Certificats acceptés pour un RT One, et celui qu'il vient de montrer s'il n'en fait pas partie. Chaque liaison a la
/// sienne : ce qui est accepté pour une radio ne vaut pas pour une autre.
#[derive(Clone)]
pub struct Trust {
    /// « serveur:port », en minuscules.
    at: String,
    refused: Arc<Mutex<Option<String>>>,
    cfg: Arc<ClientConfig>,
}

/// Une ligne des réglages : « serveur:port EMPREINTE ».
pub fn line(at: &str, print: &str) -> String {
    format!("{} {print}", at.to_lowercase())
}

/// Une version d'avant gardait l'empreinte seule, bonne pour toutes les radios. S'il n'y a qu'une radio en https, elle
/// lui revient ; sinon rien ne dit laquelle, et la question se posera de nouveau.
pub fn bind_old(certs: &mut Vec<String>, https: &[String]) {
    let old: Vec<String> = certs.iter().filter(|c| !c.contains(' ')).cloned().collect();
    certs.retain(|c| c.contains(' '));
    if let [only] = https {
        certs.extend(old.iter().map(|p| line(only, p)));
    }
    certs.sort();
    certs.dedup();
}

impl Trust {
    /// `certs` : toutes les lignes des réglages.
    pub fn new(at: &str, certs: &[String]) -> Trust {
        let (at, refused) = (at.to_lowercase(), Arc::new(Mutex::new(None)));
        let known = certs.iter().filter_map(|c| c.split_once(' ')).filter(|c| c.0 == at).map(|c| c.1.to_string()).collect();
        let cfg = config(known, refused.clone());
        Trust { at, refused, cfg }
    }
    pub fn config(&self) -> Arc<ClientConfig> {
        self.cfg.clone()
    }
    /// Le certificat refusé : son serveur, et son empreinte.
    pub fn refused(&self) -> Option<(String, String)> {
        let print = self.refused.lock().unwrap_or_else(|e| e.into_inner()).clone()?;
        Some((self.at.clone(), print))
    }
}

fn print_of(cert: &CertificateDer) -> String {
    ring::digest::digest(&ring::digest::SHA256, cert).as_ref().iter().map(|b| format!("{b:02X}")).collect::<Vec<_>>().join(":")
}

#[derive(Debug)]
struct Check {
    known: Vec<String>,
    refused: Arc<Mutex<Option<String>>>,
    web: Arc<WebPkiServerVerifier>,
    with: Arc<CryptoProvider>,
}

impl ServerCertVerifier for Check {
    fn verify_server_cert(&self, cert: &CertificateDer, more: &[CertificateDer], name: &ServerName, ocsp: &[u8], now: UnixTime) -> Result<ServerCertVerified, rustls::Error> {
        let print = print_of(cert);
        let res = if self.known.contains(&print) { Ok(ServerCertVerified::assertion()) } else { self.web.verify_server_cert(cert, more, name, ocsp, now) };
        *self.refused.lock().unwrap_or_else(|e| e.into_inner()) = res.is_err().then_some(print);
        res
    }
    fn verify_tls12_signature(&self, message: &[u8], cert: &CertificateDer, dss: &DigitallySignedStruct) -> Result<HandshakeSignatureValid, rustls::Error> {
        verify_tls12_signature(message, cert, dss, &self.with.signature_verification_algorithms)
    }
    fn verify_tls13_signature(&self, message: &[u8], cert: &CertificateDer, dss: &DigitallySignedStruct) -> Result<HandshakeSignatureValid, rustls::Error> {
        verify_tls13_signature(message, cert, dss, &self.with.signature_verification_algorithms)
    }
    fn supported_verify_schemes(&self) -> Vec<SignatureScheme> {
        self.with.signature_verification_algorithms.supported_schemes()
    }
}

fn config(known: Vec<String>, refused: Arc<Mutex<Option<String>>>) -> Arc<ClientConfig> {
    type Web = (Arc<CryptoProvider>, Arc<WebPkiServerVerifier>);
    static WEB: OnceLock<Web> = OnceLock::new();
    let (with, web) = WEB
        .get_or_init(|| {
            #[allow(deprecated)]
            let with = Arc::new(rustls::crypto::ring::default_provider());
            let roots = Arc::new(rustls::RootCertStore { roots: webpki_roots::TLS_SERVER_ROOTS.to_vec() });
            let web = WebPkiServerVerifier::builder_with_provider(roots, with.clone()).build().expect("certificats connus");
            (with, web)
        })
        .clone();
    // Une liaison reprise ne remontre pas son certificat. Elle ne peut l'être qu'ici, avec le même serveur et les mêmes
    // certificats acceptés : changer ces réglages refait tout, et oublie les anciennes liaisons.
    let c = ClientConfig::builder_with_provider(with.clone())
        .with_safe_default_protocol_versions()
        .expect("versions de TLS")
        .dangerous()
        .with_custom_certificate_verifier(Arc::new(Check { known, refused, web, with }))
        .with_no_client_auth();
    Arc::new(c)
}

/// Chiffre une liaison déjà ouverte. Rend une liaison ordinaire, à l'intérieur de ce PC : ce qui y passe ressort
/// chiffré par `sock`, et l'inverse.
pub fn pipe(mut sock: TcpStream, host: &str, trust: &Trust) -> Result<TcpStream, String> {
    let name = ServerName::try_from(host.trim_matches(['[', ']']).to_string()).map_err(|e| e.to_string())?;
    let mut conn = ClientConnection::new(trust.config(), name).map_err(|e| e.to_string())?;
    let _ = sock.set_nodelay(true);
    let _ = sock.set_read_timeout(Some(Duration::from_secs(6)));
    let _ = sock.set_write_timeout(Some(Duration::from_secs(6)));
    while conn.is_handshaking() {
        conn.complete_io(&mut sock).map_err(|e| e.to_string())?;
    }
    let io = |e: std::io::Error| e.to_string();
    let l = TcpListener::bind(("127.0.0.1", 0)).map_err(io)?;
    let near = TcpStream::connect(l.local_addr().map_err(io)?).map_err(io)?;
    let mine = near.local_addr().map_err(io)?;
    // Un autre programme de ce PC ne prend pas la place.
    let back = loop {
        let (s, from) = l.accept().map_err(io)?;
        if from == mine {
            break s;
        }
    };
    let _ = back.set_nodelay(true);
    let _ = sock.set_read_timeout(Some(Duration::from_secs(1)));
    std::thread::spawn(move || carry(sock, back, conn));
    Ok(near)
}

fn carry(mut sock: TcpStream, mut back: TcpStream, conn: ClientConnection) {
    let (Ok(out), Ok(mut from_back)) = (sock.try_clone(), back.try_clone()) else { return };
    let over = Arc::new(AtomicBool::new(false));
    // Toujours pris dans cet ordre : la sortie, puis le chiffrement.
    let (out, conn) = (Arc::new(Mutex::new(out)), Arc::new(Mutex::new(conn)));
    let up = {
        let (out, conn, over) = (out.clone(), conn.clone(), over.clone());
        std::thread::spawn(move || {
            let mut buf = [0u8; 16 * 1024];
            loop {
                let n = from_back.read(&mut buf).unwrap_or(0);
                if n == 0 || !send(&out, &conn, &buf[..n]) {
                    break;
                }
            }
            over.store(true, Ordering::Relaxed);
            let _ = from_back.shutdown(Shutdown::Both);
            if let Ok(o) = out.lock() {
                let _ = o.shutdown(Shutdown::Both);
            }
        })
    };
    let (mut raw, mut n) = ([0u8; 16 * 1024], 0);
    loop {
        // Au premier tour : ce qui est arrivé avec la fin de la poignée de main.
        let Some((plain, answer)) = open(&conn, &raw[..n]) else { break };
        if (answer && !send(&out, &conn, &[])) || (!plain.is_empty() && back.write_all(&plain).is_err()) {
            break;
        }
        n = loop {
            match sock.read(&mut raw) {
                Err(e) if matches!(e.kind(), ErrorKind::WouldBlock | ErrorKind::TimedOut) && !over.load(Ordering::Relaxed) => {}
                r => break r.unwrap_or(0),
            }
        };
        if n == 0 {
            break;
        }
    }
    let _ = back.shutdown(Shutdown::Both);
    let _ = up.join();
}

/// Déchiffre ce qui arrive. Vrai : le chiffrement a quelque chose à répondre.
fn open(conn: &Mutex<ClientConnection>, mut left: &[u8]) -> Option<(Vec<u8>, bool)> {
    let mut c = conn.lock().ok()?;
    let mut plain = vec![];
    loop {
        if !left.is_empty() {
            c.read_tls(&mut left).ok()?;
        }
        let st = c.process_new_packets().ok()?;
        let at = plain.len();
        plain.resize(at + st.plaintext_bytes_to_read(), 0);
        c.reader().read_exact(&mut plain[at..]).ok()?;
        if left.is_empty() {
            return Some((plain, c.wants_write()));
        }
    }
}

fn send(out: &Mutex<TcpStream>, conn: &Mutex<ClientConnection>, plain: &[u8]) -> bool {
    let Ok(mut out) = out.lock() else { return false };
    let mut bytes = vec![];
    {
        let Ok(mut c) = conn.lock() else { return false };
        if c.writer().write_all(plain).is_err() {
            return false;
        }
        while c.wants_write() {
            if c.write_tls(&mut bytes).is_err() {
                return false;
            }
        }
    }
    out.write_all(&bytes).is_ok()
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Une empreinte d'une version d'avant ne reste acceptée que si l'on sait pour quelle radio.
    #[test]
    fn empreintes_d_avant() {
        let old = || vec!["AA:BB".to_string(), "x.be:9420 CC".into(), "AA:BB".into()];
        let (mut one, mut two) = (old(), old());
        bind_old(&mut one, &["Radio.be:9420".into()]);
        bind_old(&mut two, &["radio.be:9420".into(), "x.be:9420".into()]);
        assert_eq!((one, two), (vec!["radio.be:9420 AA:BB".to_string(), "x.be:9420 CC".into()], vec!["x.be:9420 CC".to_string()]));
    }

    /// RT One fabrique son certificat : refusé, montré, puis accepté. Tout passe ensuite, dans les deux sens.
    #[test]
    fn certificat_de_rt_one() {
        let made = rcgen::generate_simple_self_signed(vec!["rtone".into()]).unwrap();
        let key = rustls::pki_types::PrivateKeyDer::try_from(made.signing_key.serialize_der()).unwrap();
        #[allow(deprecated)]
        let with = Arc::new(rustls::crypto::ring::default_provider());
        let cfg = rustls::ServerConfig::builder_with_provider(with).with_safe_default_protocol_versions().unwrap().with_no_client_auth();
        let cfg = Arc::new(cfg.with_single_cert(vec![made.cert.der().clone()], key).unwrap());
        let host = TcpListener::bind("127.0.0.1:0").unwrap();
        let at = host.local_addr().unwrap();
        // Renvoie ce qu'il reçoit, puis se tait à « fin ».
        std::thread::spawn(move || {
            for s in host.incoming() {
                let (mut s, mut c, mut buf) = (s.unwrap(), rustls::ServerConnection::new(cfg.clone()).unwrap(), [0u8; 4096]);
                let mut t = rustls::Stream::new(&mut c, &mut s);
                while let Ok(n @ 1..) = t.read(&mut buf) {
                    if t.write_all(&buf[..n]).is_err() || buf[..n].ends_with(b"fin") {
                        break;
                    }
                }
            }
        });
        let dial = |t: &Trust| pipe(TcpStream::connect(at).unwrap(), "127.0.0.1", t);
        let mut certs = vec![];
        let t = Trust::new(&at.to_string(), &certs);
        assert!(dial(&t).is_err());
        let (from, print) = t.refused().expect("empreinte montrée");
        assert_eq!((from.as_str(), print.as_str()), (at.to_string().as_str(), print_of(made.cert.der()).as_str()));
        // Accepté pour une autre radio, ou à la façon d'avant : il ne vaut rien ici.
        certs.extend([line("autre.be:9420", &print), print.clone()]);
        assert!(dial(&Trust::new(&at.to_string(), &certs)).is_err());
        certs.push(line(&from, &print));
        let t = Trust::new(&at.to_string(), &certs);
        dial(&t).unwrap();
        let mut s = dial(&t).unwrap();
        assert!(t.refused().is_none());
        s.set_read_timeout(Some(Duration::from_secs(10))).unwrap();
        let sent: Vec<u8> = (0..300_000u32).map(|i| (i % 251) as u8).chain(*b"fin").collect();
        let (mut w, all) = (s.try_clone().unwrap(), sent.clone());
        let up = std::thread::spawn(move || w.write_all(&all).unwrap());
        let mut got = vec![];
        s.read_to_end(&mut got).unwrap();
        up.join().unwrap();
        assert!(got == sent, "{} reçus", got.len());
    }
}
