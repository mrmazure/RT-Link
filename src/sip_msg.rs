//! Messages SIP et SDP : lecture, écriture, authentification.

use std::net::{IpAddr, SocketAddr};

#[derive(Clone, Debug, Default)]
pub struct Msg {
    /// Première ligne, sans le retour.
    pub start: String,
    pub head: Vec<(String, String)>,
    pub body: String,
}

fn long(name: &str) -> &str {
    match name.to_ascii_lowercase().as_str() {
        "v" => "Via",
        "f" => "From",
        "t" => "To",
        "i" => "Call-ID",
        "m" => "Contact",
        "l" => "Content-Length",
        "c" => "Content-Type",
        "k" => "Supported",
        "x" => "Session-Expires",
        _ => name,
    }
}

/// Coupe sur `sep`, sauf entre guillemets ou chevrons.
pub fn split(s: &str, sep: char) -> Vec<&str> {
    let (mut v, mut from, mut quote, mut angle) = (vec![], 0, false, false);
    for (i, c) in s.char_indices() {
        match c {
            '"' => quote = !quote,
            '<' if !quote => angle = true,
            '>' if !quote => angle = false,
            c if c == sep && !quote && !angle => {
                v.push(s[from..i].trim());
                from = i + c.len_utf8();
            }
            _ => {}
        }
    }
    v.push(s[from..].trim());
    v
}

impl Msg {
    pub fn parse(b: &[u8]) -> Option<Self> {
        let text = String::from_utf8_lossy(b);
        let (head, body) = text.split_once("\r\n\r\n").or_else(|| text.split_once("\n\n")).unwrap_or((&text, ""));
        let mut lines = head.lines();
        let start = lines.next()?.trim().to_string();
        if !start.contains("SIP/2.0") {
            return None;
        }
        let mut m = Msg { start, head: vec![], body: body.into() };
        for l in lines {
            if l.starts_with([' ', '\t']) {
                if let Some(last) = m.head.last_mut() {
                    last.1 += " ";
                    last.1 += l.trim();
                }
            } else if let Some((n, v)) = l.split_once(':') {
                m.head.push((long(n.trim()).into(), v.trim().into()));
            }
        }
        Some(m)
    }

    pub fn code(&self) -> Option<u16> {
        self.start.strip_prefix("SIP/2.0 ")?.get(..3)?.parse().ok()
    }
    pub fn method(&self) -> &str {
        self.start.split(' ').next().unwrap_or("")
    }
    pub fn uri(&self) -> &str {
        self.start.split(' ').nth(1).unwrap_or("")
    }
    pub fn get(&self, name: &str) -> &str {
        self.head.iter().find(|h| h.0.eq_ignore_ascii_case(name)).map_or("", |h| h.1.as_str())
    }
    /// Toutes les valeurs d'un en-tête qui peut se répéter ou se suivre par des virgules.
    pub fn all(&self, name: &str) -> Vec<String> {
        self.head.iter().filter(|h| h.0.eq_ignore_ascii_case(name)).flat_map(|h| split(&h.1, ',')).filter(|s| !s.is_empty()).map(String::from).collect()
    }
    pub fn cseq(&self) -> (u32, &str) {
        let mut p = self.get("CSeq").split_whitespace();
        (p.next().and_then(|n| n.parse().ok()).unwrap_or(0), p.next().unwrap_or(""))
    }
    pub fn branch(&self) -> String {
        self.all("Via").first().and_then(|v| param(v, "branch")).unwrap_or_default()
    }

    pub fn text(&self) -> String {
        let mut s = format!("{}\r\n", self.start);
        for (n, v) in &self.head {
            s += &format!("{n}: {v}\r\n");
        }
        s + &format!("Content-Length: {}\r\n\r\n{}", self.body.len(), self.body)
    }
    pub fn add(&mut self, n: &str, v: impl Into<String>) {
        self.head.push((n.into(), v.into()));
    }
    pub fn set(&mut self, n: &str, v: impl Into<String>) {
        self.head.retain(|h| !h.0.eq_ignore_ascii_case(n));
        self.add(n, v);
    }

    /// Réponse à cette demande, avec les en-têtes à recopier.
    pub fn reply(&self, code: u16, reason: &str, tag: &str, from: SocketAddr) -> Msg {
        let mut r = Msg { start: format!("SIP/2.0 {code} {reason}"), ..Default::default() };
        for (i, v) in self.all("Via").into_iter().enumerate() {
            let v = if i == 0 {
                let mut v = v.replace(";rport;", &format!(";rport={};", from.port()));
                if v.ends_with(";rport") {
                    v = format!("{v}={}", from.port());
                }
                if v.contains(";received=") { v } else { format!("{v};received={}", from.ip()) }
            } else {
                v
            };
            r.add("Via", v);
        }
        for v in self.all("Record-Route") {
            r.add("Record-Route", v);
        }
        r.add("From", self.get("From"));
        let to = self.get("To");
        r.add("To", if code > 100 && param(to, "tag").is_none() { format!("{to};tag={tag}") } else { to.into() });
        r.add("Call-ID", self.get("Call-ID"));
        r.add("CSeq", self.get("CSeq"));
        r
    }
}

/// Paramètre d'un en-tête, hors de l'adresse entre chevrons.
pub fn param(s: &str, name: &str) -> Option<String> {
    split(s, ';').into_iter().skip(1).find_map(|p| {
        let (n, v) = p.split_once('=').unwrap_or((p, ""));
        n.trim().eq_ignore_ascii_case(name).then(|| v.trim().trim_matches('"').to_string())
    })
}

/// L'adresse seule : `"Nom" <sip:x@y>;tag=z` donne `sip:x@y`.
pub fn uri_of(s: &str) -> &str {
    match (s.find('<'), s.rfind('>')) {
        (Some(a), Some(b)) if a < b => &s[a + 1..b],
        _ => s.split(';').next().unwrap_or("").trim(),
    }
}

pub fn user_of(s: &str) -> String {
    let u = uri_of(s);
    let u = u.split_once(':').map_or(u, |x| x.1);
    let user = match u.split_once('@') {
        Some((n, _)) => n,
        None if uri_of(s).to_ascii_lowercase().starts_with("tel:") => u,
        None => "",
    };
    unescape(user.split(';').next().unwrap_or(""))
}

fn unescape(s: &str) -> String {
    let b = s.as_bytes();
    let (mut o, mut i) = (vec![], 0);
    while i < b.len() {
        let hex = (b[i] == b'%').then(|| s.get(i + 1..i + 3).and_then(|h| u8::from_str_radix(h, 16).ok())).flatten();
        o.push(hex.unwrap_or(b[i]));
        i += if hex.is_some() { 3 } else { 1 };
    }
    String::from_utf8_lossy(&o).into_owned()
}

pub fn name_of(s: &str) -> String {
    let n = s.split('<').next().unwrap_or("").trim();
    if s.contains('<') { n.trim_matches('"').replace("\\\"", "\"").trim().into() } else { String::new() }
}

/// Le destinataire d'une adresse SIP, si elle est écrite en chiffres.
pub fn host_of(uri: &str) -> Option<SocketAddr> {
    let u = uri.split_once(':')?.1;
    let u = u.rsplit_once('@').map_or(u, |x| x.1);
    let h = u.split([';', '?']).next()?;
    h.parse().ok().or_else(|| h.parse::<IpAddr>().ok().map(|i| (i, 5060).into()))
}

// ---------------------------------------------------------------- authentification

#[derive(Clone, Debug, Default, PartialEq)]
pub struct Challenge {
    pub realm: String,
    pub nonce: String,
    opaque: Option<String>,
    algorithm: Option<String>,
    qop: bool,
    pub proxy: bool,
    pub stale: bool,
}

impl Challenge {
    pub fn of(m: &Msg) -> Option<Self> {
        let proxy = m.code() == Some(407);
        let name = if proxy { "Proxy-Authenticate" } else { "WWW-Authenticate" };
        let read = |h: &(String, String)| {
            let v = h.1.trim();
            let rest = v.get(..6).filter(|d| d.eq_ignore_ascii_case("digest")).map(|_| &v[6..])?;
            let mut c = Challenge { proxy, ..Default::default() };
            for p in split(rest, ',') {
                let Some((n, v)) = p.split_once('=') else { continue };
                let v = v.trim().trim_matches('"').to_string();
                match n.trim().to_ascii_lowercase().as_str() {
                    "realm" => c.realm = v,
                    "nonce" => c.nonce = v,
                    "opaque" => c.opaque = Some(v),
                    "algorithm" => c.algorithm = Some(v),
                    "qop" => c.qop = v.split(',').any(|q| q.trim().eq_ignore_ascii_case("auth")),
                    "stale" => c.stale = v.eq_ignore_ascii_case("true"),
                    _ => {}
                }
            }
            Some(c)
        };
        // MD5 quand il est proposé, comme partout ; SHA-256 chez un opérateur qui n'accepte plus que lui.
        let all: Vec<Self> = m.head.iter().filter(|h| h.0.eq_ignore_ascii_case(name)).filter_map(read).collect();
        let by = |n: &str| all.iter().find(|c| c.algorithm.as_deref().unwrap_or("MD5").eq_ignore_ascii_case(n)).cloned();
        by("MD5").or_else(|| by("SHA-256"))
    }

    pub fn answer(&self, user: &str, pass: &str, method: &str, uri: &str, count: u32) -> (&'static str, String) {
        self.with(user, pass, method, uri, count, &format!("{:08x}", rand::random::<u32>()))
    }

    fn with(&self, user: &str, pass: &str, method: &str, uri: &str, count: u32, cnonce: &str) -> (&'static str, String) {
        let sha = self.algorithm.as_ref().is_some_and(|a| a.eq_ignore_ascii_case("SHA-256"));
        let h = |s: String| {
            if sha {
                ring::digest::digest(&ring::digest::SHA256, s.as_bytes()).as_ref().iter().map(|b| format!("{b:02x}")).collect()
            } else {
                format!("{:x}", md5::compute(s))
            }
        };
        let (a, b) = (h(format!("{user}:{}:{pass}", self.realm)), h(format!("{method}:{uri}")));
        let r = if self.qop { h(format!("{a}:{}:{count:08x}:{cnonce}:auth:{b}", self.nonce)) } else { h(format!("{a}:{}:{b}", self.nonce)) };
        let mut s = format!("Digest username=\"{user}\", realm=\"{}\", nonce=\"{}\", uri=\"{uri}\", response=\"{r}\"", self.realm, self.nonce);
        if let Some(a) = &self.algorithm {
            s += &format!(", algorithm={a}");
        }
        if let Some(o) = &self.opaque {
            s += &format!(", opaque=\"{o}\"");
        }
        if self.qop {
            s += &format!(", qop=auth, nc={count:08x}, cnonce=\"{cnonce}\"");
        }
        (if self.proxy { "Proxy-Authorization" } else { "Authorization" }, s)
    }
}

// ---------------------------------------------------------------- SDP

#[derive(Clone, Debug, PartialEq)]
pub struct Sdp {
    pub addr: SocketAddr,
    /// Types proposés, dans l'ordre de préférence.
    pub codecs: Vec<u8>,
    pub dtmf: Option<u8>,
    /// Ce que l'autre bout fait : envoie, reçoit.
    pub sends: bool,
    pub receives: bool,
}

impl Sdp {
    pub fn parse(s: &str) -> Option<Self> {
        let (mut ip, mut port, mut in_audio, mut seen) = (None, 0u16, false, false);
        // Avant la première section, tout vaut pour l'appel entier.
        let mut top = true;
        let mut o = Sdp { addr: ([0, 0, 0, 0], 0).into(), codecs: vec![], dtmf: None, sends: true, receives: true };
        for l in s.lines() {
            let Some((k, v)) = l.trim().split_once('=') else { continue };
            match k {
                "m" => {
                    top = false;
                    in_audio = v.starts_with("audio") && !seen;
                    if in_audio {
                        seen = true;
                        let mut w = v.split_whitespace().skip(1);
                        port = w.next()?.split('/').next()?.parse().ok()?;
                        o.codecs = w.skip(1).filter_map(|t| t.parse().ok()).filter(|t| matches!(t, 0 | 8)).collect();
                    }
                }
                "c" if in_audio || top => ip = v.split_whitespace().nth(2).and_then(|a| a.split('/').next()?.parse::<IpAddr>().ok()).or(ip),
                "a" if in_audio || top => {
                    let v = v.trim();
                    if let Some(r) = v.strip_prefix("rtpmap:") {
                        let (t, n) = r.split_once([' ', '\t']).unwrap_or((r, ""));
                        if n.trim().to_ascii_lowercase().starts_with("telephone-event/8000") {
                            o.dtmf = t.trim().parse().ok();
                        }
                    }
                    match v {
                        "sendonly" => o.receives = false,
                        "recvonly" => o.sends = false,
                        "inactive" => (o.sends, o.receives) = (false, false),
                        // Dit pour le son lui-même : l'emporte sur ce qui est dit pour tout l'appel.
                        "sendrecv" => (o.sends, o.receives) = (true, true),
                        _ => {}
                    }
                }
                _ => {}
            }
        }
        let ip = ip?;
        // Ancienne façon de mettre en attente.
        if ip.is_unspecified() {
            o.receives = false;
        }
        o.addr = (ip, port).into();
        (seen && port > 0).then_some(o)
    }

    pub fn write(ip: IpAddr, port: u16, codecs: &[u8], dtmf: Option<u8>, version: u32, dir: &str) -> String {
        let fam = if ip.is_ipv6() { "IP6" } else { "IP4" };
        let types: String = codecs.iter().map(|c| format!(" {c}")).collect();
        let maps: String = codecs.iter().map(|c| format!("a=rtpmap:{c} {}/8000\r\n", if *c == 8 { "PCMA" } else { "PCMU" })).collect();
        let (kind, keys) = dtmf.map_or_else(Default::default, |d| (format!(" {d}"), format!("a=rtpmap:{d} telephone-event/8000\r\na=fmtp:{d} 0-15\r\n")));
        format!(
            "v=0\r\no=rtvoip {port} {version} IN {fam} {ip}\r\ns=RT Voip\r\nc=IN {fam} {ip}\r\nt=0 0\r\nm=audio {port} RTP/AVP{types}{kind}\r\n{maps}{keys}a=ptime:20\r\na={dir}\r\n"
        )
    }
}

/// Ce que veut dire un refus.
pub fn reason(code: u16) -> String {
    match code {
        401 | 407 => k!("identifiant ou mot de passe refusé").into(),
        402 => k!("crédit épuisé").into(),
        403 => k!("appel interdit par l'opérateur").into(),
        404 | 410 | 604 => k!("numéro inconnu").into(),
        408 | 480 => k!("ne répond pas").into(),
        484 | 485 => k!("numéro incomplet").into(),
        486 | 600 => k!("occupé").into(),
        487 => k!("annulé").into(),
        488 | 606 | 415 => k!("codecs refusés par l'opérateur").into(),
        500..=599 => crate::i18n::raw(k!("panne chez l'opérateur ({})"), code),
        603 => k!("refusé").into(),
        c => crate::i18n::raw(k!("échec ({})"), c),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn lecture() {
        let raw = "INVITE sip:0100@10.0.0.2:5062 SIP/2.0\r\nv: SIP/2.0/UDP a.fr;branch=z9hG4bK1;rport, SIP/2.0/UDP b.fr;branch=z9hG4bK2\r\nVia: SIP/2.0/UDP c.fr;branch=z3\r\nRecord-Route: <sip:p1;lr>,<sip:p2;lr>\r\nf: \"Durand, Jean\" <sip:%2B33612345678@a.fr;user=phone>;tag=abc\r\nt: <sip:0100@a.fr>\r\ni: x1\r\nCSeq: 7 INVITE\r\nSubject: un\r\n deux\r\n\r\nv=0\r\n";
        let m = Msg::parse(raw.as_bytes()).unwrap();
        assert_eq!((m.method(), m.uri(), m.cseq(), m.branch().as_str()), ("INVITE", "sip:0100@10.0.0.2:5062", (7, "INVITE"), "z9hG4bK1"));
        assert_eq!((m.all("Via").len(), m.all("Record-Route").len(), m.get("Subject")), (3, 2, "un deux"));
        let f = m.get("From");
        assert_eq!((name_of(f).as_str(), user_of(f).as_str(), param(f, "tag").as_deref()), ("Durand, Jean", "+33612345678", Some("abc")));
        let r = m.reply(180, "Ringing", "T", "1.2.3.4:5060".parse().unwrap());
        let t = r.text();
        assert!(t.contains("branch=z9hG4bK1;rport=5060;received=1.2.3.4") && t.contains("To: <sip:0100@a.fr>;tag=T") && t.ends_with("Content-Length: 0\r\n\r\n"), "{t}");
        assert_eq!(r.all("Via").len(), 3);
        assert!(Msg::parse(b"GET / HTTP/1.1\r\n\r\n").is_none() && Msg::parse(b"\r\n\r\n").is_none());
        assert_eq!(user_of("<tel:+33612345678>"), "+33612345678");
        assert_eq!(host_of("sip:x@10.0.0.1:5070;transport=udp"), Some("10.0.0.1:5070".parse().unwrap()));
        // Une lettre accentuée coupée ne fait rien planter.
        assert_eq!(user_of("sip:%C3é@x"), "\u{fffd}é");
    }

    #[test]
    fn authentification() {
        // Exemple de la RFC 2617.
        let mut m = Msg { start: "SIP/2.0 401 Unauthorized".into(), ..Default::default() };
        m.add("WWW-Authenticate", "Digest realm=\"r\", nonce=\"n\", algorithm=SHA-256, qop=\"auth\"");
        m.add("WWW-Authenticate", "Digest realm=\"testrealm@host.com\", qop=\"auth,auth-int\", nonce=\"dcd98b7102dd2f0e8b11d0f600bfb0c093\", opaque=\"5ccc069c403ebaf9f0171e9517f40e41\"");
        let c = Challenge::of(&m).unwrap();
        let (h, v) = c.with("Mufasa", "Circle Of Life", "GET", "/dir/index.html", 1, "0a4f113b");
        assert_eq!(h, "Authorization");
        assert!(v.contains("response=\"6629fae49393a05397450978507c4ef1\"") && v.contains("opaque=\"5ccc") && v.contains("nc=00000001"), "{v}");
        // Exemple de la RFC 7616 : SHA-256 seul.
        let mut m = Msg { start: "SIP/2.0 401 Unauthorized".into(), ..Default::default() };
        m.add("WWW-Authenticate", "Digest realm=\"http-auth@example.org\", qop=\"auth, auth-int\", algorithm=SHA-256, nonce=\"7ypf/xlj9XXwfDPEoM4URrv/xwf94BcCAzFZH4GiTo0v\", opaque=\"FQhe/qaU925kfnzjCev0ciny7QMkPqMAFRtzCUYo5tdS\"");
        let (_, v) = Challenge::of(&m).unwrap().with("Mufasa", "Circle of Life", "GET", "/dir/index.html", 1, "f2/wE4q74E6zIJEtWaHKaf5wv/H5QzzpXusqGemxURZJ");
        assert!(v.contains("response=\"753927fa0e85d155564e2e272a28d1802ca10daf4496794697cf8db5856cb6c1\"") && v.contains("algorithm=SHA-256"), "{v}");
    }

    #[test]
    fn sdp() {
        let s = Sdp::write("10.0.0.1".parse().unwrap(), 16000, &[8, 0], Some(101), 1, "sendrecv");
        let p = Sdp::parse(&s).unwrap();
        assert_eq!((p.addr, p.codecs, p.dtmf, p.sends, p.receives), ("10.0.0.1:16000".parse().unwrap(), vec![8, 0], Some(101), true, true));
        let p = Sdp::parse("v=0\r\nc=IN IP4 1.1.1.1\r\nm=audio 4000 RTP/AVP 9 0 96\r\nc=IN IP4 2.2.2.2\r\na=rtpmap:96 telephone-event/8000\r\na=sendonly\r\nm=video 5000 RTP/AVP 8\r\nc=IN IP4 3.3.3.3\r\n").unwrap();
        assert_eq!((p.addr, p.codecs, p.dtmf, p.receives), ("2.2.2.2:4000".parse().unwrap(), vec![0], Some(96), false));
        assert!(Sdp::parse("v=0\r\n").is_none());
    }

    #[test]
    fn sdp_inhabituel() {
        let p = Sdp::parse("v=0\r\nc=IN IP4 1.1.1.1\r\nm=audio 4000 RTP/AVP 8 97 96\r\na=rtpmap:97\r\na=rtpmap:96\ttelephone-event/8000\r\n").expect("une ligne inhabituelle ne refuse pas l'appel");
        assert_eq!((p.codecs, p.dtmf), (vec![8], Some(96)));
        let p = Sdp::parse("v=0\r\nc=IN IP4 1.1.1.1\r\nm=video 5000 RTP/AVP 99\r\nc=IN IP4 3.3.3.3\r\na=inactive\r\nm=audio 4000 RTP/AVP 8\r\n").unwrap();
        assert_eq!((p.addr, p.sends, p.receives), ("1.1.1.1:4000".parse().unwrap(), true, true));
        let p = Sdp::parse("v=0\r\nc=IN IP4 1.1.1.1\r\na=sendonly\r\nm=audio 4000 RTP/AVP 8\r\na=sendrecv\r\n").unwrap();
        assert_eq!((p.sends, p.receives), (true, true));
    }
}
