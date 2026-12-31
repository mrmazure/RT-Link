use super::*;
use std::sync::mpsc::RecvTimeoutError;

/// Un faux opérateur, sur ce PC.
struct Op {
    sock: UdpSocket,
    peer: Option<SocketAddr>,
}

impl Op {
    fn new() -> Self {
        let sock = UdpSocket::bind("127.0.0.1:0").unwrap();
        sock.set_read_timeout(Some(Duration::from_millis(100))).unwrap();
        Self { sock, peer: None }
    }
    fn port(&self) -> u16 {
        self.sock.local_addr().unwrap().port()
    }
    /// Le prochain message dont la première ligne contient `want`.
    fn wait(&mut self, want: &str, ms: u64) -> Option<Msg> {
        let end = Instant::now() + Duration::from_millis(ms);
        let mut b = [0u8; 8192];
        while Instant::now() < end {
            if let Ok((n, from)) = self.sock.recv_from(&mut b) {
                self.peer = Some(from);
                if let Some(m) = Msg::parse(&b[..n]) {
                    if m.start.contains(want) {
                        return Some(m);
                    }
                }
            }
        }
        None
    }
    fn get(&mut self, want: &str) -> Msg {
        self.wait(want, 4000).unwrap_or_else(|| panic!("jamais reçu : {want}"))
    }
    fn say(&self, m: &Msg) {
        self.sock.send_to(m.text().as_bytes(), self.peer.unwrap()).unwrap();
    }
    fn reply(&self, to: &Msg, code: u16, more: &[(&str, &str)], body: &str) {
        let mut r = to.reply(code, "X", "tag-op", self.peer.unwrap());
        for (n, v) in more {
            r.add(n, *v);
        }
        r.body = body.into();
        self.say(&r);
    }
    fn contact(&self) -> String {
        format!("<sip:op@127.0.0.1:{}>", self.port())
    }
    fn accept_register(&mut self) -> Msg {
        let r = self.get("REGISTER");
        self.reply(&r, 200, &[("Contact", &format!("{};expires=100", r.get("Contact")))], "");
        r
    }
    fn invite(&self, call_id: &str, seq: u32, to_tag: &str, branch: &str, body: &str) -> Msg {
        let mut m = Msg { start: "INVITE sip:0100@127.0.0.1 SIP/2.0".into(), ..Default::default() };
        m.add("Via", format!("SIP/2.0/UDP 127.0.0.1:{};branch=z9hG4bK{branch}", self.port()));
        m.add("From", "\"Camille\" <sip:+33612345678@op>;tag=eux");
        m.add("To", if to_tag.is_empty() { "<sip:0100@op>".into() } else { format!("<sip:0100@op>;tag={to_tag}") });
        m.add("Call-ID", call_id);
        m.add("CSeq", format!("{seq} INVITE"));
        m.add("Contact", self.contact());
        m.add("Record-Route", format!("<sip:127.0.0.1:{};lr;n=1>", self.port()));
        m.body = body.into();
        m
    }
    fn follow(&self, inv: &Msg, method: &str, to: &str, branch: &str) -> Msg {
        let mut m = inv.clone();
        m.start = inv.start.replace("INVITE", method);
        m.set("Via", format!("SIP/2.0/UDP 127.0.0.1:{};branch=z9hG4bK{branch}", self.port()));
        m.set("To", to);
        m.set("CSeq", format!("{} {method}", if method == "ACK" || method == "CANCEL" { inv.cseq().0 } else { inv.cseq().0 + 1 }));
        m.body.clear();
        m
    }
}

struct Desk {
    line: Line,
    rx: Receiver<Event>,
}

impl Desk {
    fn open(op: &Op) -> Self {
        let a = Account { id: 1, server: "127.0.0.1".into(), port: op.port(), username: "0100".into(), password: "bon".into(), local_port: 46_000 + rand::random::<u16>() % 4000, rtp_port_start: 47_000, ..Default::default() };
        let (tx, rx) = channel();
        let tx = std::sync::Mutex::new(tx);
        Self { line: Line::open(a, Arc::new(move |e| drop(tx.lock().unwrap().send(e)))), rx }
    }
    fn next(&self, ms: u64) -> Option<Event> {
        loop {
            match self.rx.recv_timeout(Duration::from_millis(ms)) {
                Ok(Event::Log { .. }) => {}
                Ok(e) => return Some(e),
                Err(RecvTimeoutError::Timeout) => return None,
                Err(_) => panic!("moteur arrêté"),
            }
        }
    }
    fn reg(&self, want: Reg) -> String {
        loop {
            if let Event::Reg { state, text, .. } = self.next(4000).expect("aucun état") {
                if state == want {
                    return text;
                }
            }
        }
    }
    fn ready(op: &mut Op) -> Self {
        let d = Self::open(op);
        op.accept_register();
        d.reg(Reg::Ok);
        d
    }
    fn dial(&self, n: &str) -> (u64, Arc<Media>) {
        let (call, media) = (next_call(), Media::new(47_000).unwrap());
        self.line.send(Cmd::Dial { call, number: n.into(), media: media.clone() });
        (call, media)
    }
    fn ended(&self, id: u64) -> String {
        loop {
            match self.next(4000).expect("fin d'appel jamais annoncée") {
                Event::Ended { call, reason } if call == id => return reason,
                _ => {}
            }
        }
    }
    fn rings(&self) -> (u64, String, String, Arc<Media>) {
        match self.next(3000) {
            Some(Event::Incoming { call, number, name, media, .. }) => (call, number, name, media),
            None => panic!("l'appel n'est pas annoncé"),
            Some(Event::Reg { text, .. }) => panic!("état inattendu : {text}"),
            Some(Event::Ended { reason, .. }) => panic!("fin inattendue : {reason}"),
            Some(_) => panic!("autre événement"),
        }
    }
}

const SDP: &str = "v=0\r\nc=IN IP4 127.0.0.1\r\nm=audio 40000 RTP/AVP 0 8 101\r\na=rtpmap:101 telephone-event/8000\r\n";

#[test]
fn inscription_et_mauvais_mot_de_passe() {
    let mut op = Op::new();
    let mut d = Desk::open(&op);
    let r = op.get("REGISTER");
    assert!(r.get("Authorization").is_empty());
    // Une demande perdue est répétée à l'identique.
    let again = op.get("REGISTER");
    assert_eq!(again.branch(), r.branch());
    let auth = [("WWW-Authenticate", "Digest realm=\"op\", nonce=\"n1\", qop=\"auth\"")];
    op.reply(&r, 401, &auth, "");
    let r = op.wait("REGISTER", 3000).filter(|m| !m.get("Authorization").is_empty()).or_else(|| Some(op.get("REGISTER"))).unwrap();
    let a = r.get("Authorization");
    let field = |k: &str| split(&a[7..], ',').into_iter().find_map(|p| p.strip_prefix(&format!("{k}=")).map(|v| v.trim_matches('"').to_string())).unwrap();
    let h = |s: String| format!("{:x}", md5::compute(s));
    let want = h(format!("{}:n1:{}:{}:auth:{}", h("0100:op:bon".into()), field("nc"), field("cnonce"), h(format!("REGISTER:{}", field("uri")))));
    assert_eq!(field("response"), want);
    op.reply(&r, 200, &[("Expires", "100")], "");
    d.reg(Reg::Ok);
    // En partant, le compte est rendu.
    d.line.stop();
    let bye = op.get("REGISTER");
    assert_eq!(bye.get("Expires"), "0");
    op.reply(&bye, 200, &[], "");
    d.line.wait();

    // Mauvais mot de passe : une seule tentative, pas de boucle.
    let mut op = Op::new();
    let d = Desk::open(&op);
    for n in ["a", "b"] {
        let r = op.get("REGISTER");
        op.reply(&r, 401, &[("WWW-Authenticate", &format!("Digest realm=\"op\", nonce=\"{n}\""))], "");
    }
    assert!(d.reg(Reg::Error).contains("mot de passe"));
    assert!(op.wait("REGISTER", 1500).is_none());
    // Un appel n'est pas présenté comme parti.
    let (id, _) = d.dial("17");
    assert!(d.ended(id).contains("non connecté"));
}

#[test]
fn appel_sortant() {
    let mut op = Op::new();
    let d = Desk::ready(&mut op);
    let (id, media) = d.dial("0612345678");
    let inv = op.get("INVITE");
    assert!(inv.start.contains("sip:0612345678@127.0.0.1") && inv.body.contains(&format!("m=audio {} RTP/AVP 8 0 101", media.port)));
    op.reply(&inv, 407, &[("Proxy-Authenticate", "Digest realm=\"op\", nonce=\"z\"")], "");
    assert_eq!(op.get("ACK").branch(), inv.branch());
    let inv = op.get("INVITE");
    assert!(inv.cseq().0 == 2 && inv.get("Proxy-Authorization").contains("nonce=\"z\""));
    let contact = op.contact();
    let near = format!("<sip:127.0.0.1:{};lr>", op.port());
    let head = [("Contact", contact.as_str()), ("Record-Route", "<sip:p2.op;lr>"), ("Record-Route", near.as_str())];
    op.reply(&inv, 180, &[], "");
    assert!(matches!(d.next(2000), Some(Event::Progress { call }) if call == id));
    op.reply(&inv, 200, &head, SDP);
    let ack = op.get("ACK");
    assert_ne!(ack.branch(), inv.branch());
    assert!(ack.start.contains("sip:op@127.0.0.1") && ack.get("To").contains("tag-op") && ack.cseq().0 == 2);
    assert_eq!(ack.all("Route"), [near.as_str(), "<sip:p2.op;lr>"]);
    assert!(matches!(d.next(2000), Some(Event::Connected { call }) if call == id));
    // Notre accusé s'est perdu : l'opérateur répète, nous aussi.
    op.reply(&inv, 200, &head, SDP);
    op.get("ACK");
    assert_eq!(media.codec.load(Relaxed), PCMA);
    d.line.send(Cmd::Hangup(id));
    let bye = op.get("BYE");
    assert!(bye.cseq().0 == 3 && bye.get("To").contains("tag-op"));
    op.reply(&bye, 200, &[], "");
}

#[test]
fn refus_et_annulation() {
    let mut op = Op::new();
    let d = Desk::ready(&mut op);
    let (id, _) = d.dial("1");
    let inv = op.get("INVITE");
    op.reply(&inv, 486, &[], "");
    assert_eq!(op.get("ACK").branch(), inv.branch());
    assert_eq!(d.ended(id), "occupé");

    // Raccroché pendant que ça sonne.
    let (id, _) = d.dial("2");
    let inv = op.get("INVITE");
    op.reply(&inv, 180, &[], "");
    d.next(2000);
    d.line.send(Cmd::Hangup(id));
    let c = op.get("CANCEL");
    assert_eq!((c.branch(), c.cseq()), (inv.branch(), (1, "CANCEL")));
    op.reply(&c, 200, &[], "");
    op.reply(&inv, 487, &[], "");
    op.get("ACK");
    assert_eq!(d.ended(id), "annulé");

    // Raccroché avant toute réponse : l'annulation attend la première.
    let (id, _) = d.dial("3");
    let inv = op.get("INVITE");
    d.line.send(Cmd::Hangup(id));
    assert!(op.wait("CANCEL", 300).is_none());
    op.reply(&inv, 100, &[], "");
    op.get("CANCEL");
    // … et l'autre décroche quand même au même instant.
    op.reply(&inv, 200, &[("Contact", &op.contact())], SDP);
    op.get("ACK");
    op.get("BYE");
}

#[test]
fn appel_entrant() {
    let mut op = Op::new();
    let d = Desk::ready(&mut op);
    let inv = op.invite("e1", 1, "", "a", SDP);
    op.say(&inv);
    let ring = op.get("180");
    let (id, number, name, media) = d.rings();
    assert_eq!((number.as_str(), name.as_str()), ("+33612345678", "Camille"));
    // Invitation répétée : toujours un seul appel.
    op.say(&inv);
    op.get("180");
    d.line.send(Cmd::Answer(id));
    let ok = op.get("200");
    assert_eq!(ok.get("To"), ring.get("To"));
    assert!(ok.body.contains(&format!("m=audio {} RTP/AVP 8 101", media.port)), "{}", ok.body);
    // Tant que l'accusé manque, la réponse est répétée ; après, plus.
    op.get("200");
    op.say(&op.follow(&inv, "ACK", ok.get("To"), "b"));
    assert!(op.wait("200", 1500).is_none());
    // L'opérateur vérifie l'appel et déplace le son : l'appel continue.
    let mut re = op.invite("e1", 2, &param(ok.get("To"), "tag").unwrap(), "c", &SDP.replace("40000", "41000"));
    re.add("Supported", "timer");
    re.add("Session-Expires", "1800;refresher=uac");
    op.say(&re);
    let ok = op.get("200");
    assert!(ok.get("Session-Expires").contains("uac") && ok.body.contains("o=rtvoip"));
    op.say(&op.follow(&re, "ACK", ok.get("To"), "d"));
    let mut up = op.follow(&re, "UPDATE", ok.get("To"), "e");
    up.set("CSeq", "3 UPDATE");
    op.say(&up);
    op.get("200");
    // Mise en attente par l'autre côté.
    let mut hold = op.invite("e1", 4, &param(ok.get("To"), "tag").unwrap(), "f", &format!("{SDP}a=sendonly\r\n"));
    hold.add("X", "1");
    op.say(&hold);
    assert!(op.get("200").body.contains("a=recvonly") && !media.sending.load(Relaxed));
    op.say(&op.follow(&hold, "ACK", ok.get("To"), "g"));
    let mut bye = op.follow(&hold, "BYE", ok.get("To"), "h");
    bye.set("CSeq", "5 BYE");
    op.say(&bye);
    op.get("200");
    assert!(d.ended(id).contains("raccroché"));
    op.say(&op.follow(&hold, "BYE", ok.get("To"), "i"));
    op.get("481");
}

#[test]
fn entrant_annule_refuse_ou_etranger() {
    let mut op = Op::new();
    let d = Desk::ready(&mut op);
    let inv = op.invite("x1", 1, "", "a", SDP);
    op.say(&inv);
    let (id, ..) = d.rings();
    op.get("180");
    op.say(&op.follow(&inv, "CANCEL", inv.get("To"), "a"));
    op.get("200");
    let no = op.get("487");
    assert_eq!(d.ended(id), "l'auditeur a raccroché");
    // Le refus est répété jusqu'à l'accusé.
    op.get("487");
    op.say(&op.follow(&inv, "ACK", no.get("To"), "a"));
    assert!(op.wait("487", 2500).is_none());

    let mut inv = op.invite("x2", 1, "", "b", SDP);
    inv.set("From", "\"Anonymous\" <sip:anonymous@anonymous.invalid>;tag=q");
    op.say(&inv);
    let (id, number, name, _) = d.rings();
    assert_eq!((number.as_str(), name.as_str()), ("", ""));
    d.line.send(Cmd::Hangup(id));
    op.get("486");

    // Codec inconnu.
    op.say(&op.invite("x3", 1, "", "c", "v=0\r\nc=IN IP4 127.0.0.1\r\nm=audio 40000 RTP/AVP 9\r\n"));
    op.get("488");
    // Sans description du son : c'est nous qui proposons.
    let inv = op.invite("x4", 1, "", "d", "");
    op.say(&inv);
    let (id, .., media) = d.rings();
    d.line.send(Cmd::Answer(id));
    let ok = op.get("200");
    assert!(ok.body.contains("RTP/AVP 8 0 101"));
    let mut ack = op.follow(&inv, "ACK", ok.get("To"), "e");
    ack.body = SDP.into();
    op.say(&ack);
    std::thread::sleep(Duration::from_millis(150));
    assert_eq!((media.codec.load(Relaxed), media.dtmf.load(Relaxed)), (PCMA, 101));


}

/// Le son passe vraiment dans les deux sens après la négociation.
#[test]
fn son_etabli() {
    let mut op = Op::new();
    let d = Desk::ready(&mut op);
    let far = Media::new(48_000).unwrap();
    let inv = op.invite("s1", 1, "", "a", &SDP.replace("40000", &far.port.to_string()));
    op.say(&inv);
    let (id, .., media) = d.rings();
    d.line.send(Cmd::Answer(id));
    let ok = op.get("200");
    op.say(&op.follow(&inv, "ACK", ok.get("To"), "b"));
    far.set_remote(Sdp::parse(&ok.body).unwrap().addr);
    let mut out = [0.0; 160];
    for _ in 0..10 {
        far.send(&mut [0.25; 160]);
        media.send(&mut [0.5; 160]);
        std::thread::sleep(Duration::from_millis(5));
    }
    crate::media::lock(&media.jitter).pull(&mut out);
    assert!((out[5] - 0.25).abs() < 0.02);
    crate::media::lock(&far.jitter).pull(&mut out);
    assert!((out[5] - 0.5).abs() < 0.02);
}

/// La connexion saute pendant un appel : raccrocher prévient quand même l'opérateur.
#[test]
fn raccrocher_pendant_une_panne() {
    let mut op = Op::new();
    let d = Desk::open(&op);
    let r = op.get("REGISTER");
    op.reply(&r, 200, &[("Expires", "14")], "");
    d.reg(Reg::Ok);
    let (id, _) = d.dial("3");
    let inv = op.get("INVITE");
    // Un opérateur qui se présente par son nom, pas par son adresse.
    op.reply(&inv, 200, &[("Contact", "<sip:op@sip.op.invalid>")], SDP);
    op.get("ACK");
    let r = op.wait("REGISTER", 14_000).expect("renouvellement");
    op.reply(&r, 503, &[], "");
    d.reg(Reg::Error);
    d.line.send(Cmd::Hangup(id));
    op.get("BYE");
}

#[test]
fn deux_annulations_ensemble() {
    let mut op = Op::new();
    let d = Desk::ready(&mut op);
    let (a, _) = d.dial("1");
    let one = op.get("INVITE sip:1@");
    let (b, _) = d.dial("2");
    let two = op.get("INVITE sip:2@");
    d.line.send(Cmd::Hangup(a));
    d.line.send(Cmd::Hangup(b));
    op.reply(&one, 100, &[], "");
    op.reply(&two, 100, &[], "");
    let mut seen = std::collections::BTreeSet::new();
    let end = Instant::now() + Duration::from_secs(3);
    while seen.len() < 2 && Instant::now() < end {
        if let Some(c) = op.wait("CANCEL", 500) {
            seen.insert(c.get("Call-ID").to_string());
        }
    }
    assert_eq!(seen.len(), 2, "chaque appel annulé l'est chez l'opérateur");
}

/// Le délai imposé par l'opérateur compte même quand il complète notre adresse.
#[test]
fn delai_de_l_operateur() {
    let mut op = Op::new();
    let d = Desk::open(&op);
    let r = op.get("REGISTER");
    let c = r.get("Contact").replace('>', ";transport=udp>;expires=14");
    op.reply(&r, 200, &[("Contact", &c)], "");
    d.reg(Reg::Ok);
    assert!(op.wait("REGISTER", 13_000).is_some());
}

/// La durée réclamée est prise une fois ; refusée encore, l'opérateur n'est pas bombardé de demandes.
#[test]
fn duree_trop_courte() {
    let mut op = Op::new();
    let d = Desk::open(&op);
    let r = op.get("REGISTER");
    op.reply(&r, 423, &[("Min-Expires", "7200")], "");
    let r = op.get("REGISTER");
    assert_eq!(r.get("Expires"), "7200");
    op.reply(&r, 423, &[("Min-Expires", "7200")], "");
    d.reg(Reg::Error);
    assert!(op.wait("REGISTER", 1500).is_none());
}

/// Connaître le numéro de la station ne suffit pas pour la faire sonner.
#[test]
fn appel_d_un_inconnu() {
    let mut op = Op::new();
    let d = Desk::ready(&mut op);
    // L'adresse de cet ordinateur sur son réseau ; sans réseau, l'essai ne dit rien.
    let Ok(here) = UdpSocket::bind("0.0.0.0:0").and_then(|u| u.connect("192.0.2.1:9").and_then(|_| u.local_addr())) else { return };
    let sock = UdpSocket::bind((here.ip(), 0)).unwrap();
    sock.set_read_timeout(Some(Duration::from_millis(100))).unwrap();
    let mut bad = Op { sock, peer: op.peer.map(|p| (here.ip(), p.port()).into()) };
    bad.say(&bad.invite("faux", 1, "", "z", SDP));
    match d.next(3000) {
        Some(Event::Warn { text }) => assert!(text.contains(&here.ip().to_string()), "{text}"),
        Some(Event::Incoming { .. }) => panic!("l'appel d'un inconnu a sonné"),
        Some(_) => panic!("autre événement"),
        None => panic!("l'appel ignoré doit être signalé"),
    }
    bad.say(&bad.invite("faux2", 1, "", "y", SDP));
    assert!(bad.wait("SIP/2.0", 500).is_none() && d.next(100).is_none(), "aucune réponse, un seul avertissement");
    // Un vrai appel raccroché depuis une autre machine de l'opérateur l'est bien.
    let inv = op.invite("vrai", 1, "", "a", SDP);
    op.say(&inv);
    let (id, ..) = d.rings();
    d.line.send(Cmd::Answer(id));
    let ok = op.get("200");
    op.say(&op.follow(&inv, "ACK", ok.get("To"), "b"));
    bad.say(&bad.follow(&inv, "BYE", ok.get("To"), "c"));
    assert!(d.ended(id).contains("raccroché"));
}
