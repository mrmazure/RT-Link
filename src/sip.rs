//! Moteur SIP : un fil et un port par compte. Chaque appel a un numéro unique, jamais réutilisé.

use crate::config::Account;
use crate::i18n::{raw, show};
use crate::media::{Media, NO_DTMF, PCMA, PCMU};
use crate::secret;
use crate::sip_msg::*;
use std::collections::HashMap;
use std::net::{IpAddr, SocketAddr, ToSocketAddrs, UdpSocket};
use std::sync::atomic::{AtomicU64, Ordering::Relaxed};
use std::sync::mpsc::{channel, Receiver, Sender, TryRecvError};
use std::sync::Arc;
use std::time::{Duration, Instant};

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Reg {
    Off,
    Trying,
    Ok,
    Error,
}

pub enum Event {
    Reg { account: u64, state: Reg, text: String },
    Incoming { account: u64, call: u64, number: String, name: String, media: Arc<Media> },
    /// L'autre bout sonne.
    Progress { call: u64 },
    Connected { call: u64 },
    Ended { call: u64, reason: String },
    Log { account: u64, text: String },
    /// À montrer tout de suite, pas seulement dans le diagnostic.
    Warn { text: String },
}

pub enum Cmd {
    Dial { call: u64, number: String, media: Arc<Media> },
    Answer(u64),
    /// Refuse, annule ou raccroche, selon où en est l'appel.
    Hangup(u64),
    Stop,
}

/// Un numéro d'appel jamais encore donné.
pub fn next_call() -> u64 {
    static N: AtomicU64 = AtomicU64::new(1);
    N.fetch_add(1, Relaxed)
}

pub struct Line {
    pub account: Account,
    tx: Sender<Cmd>,
    done: Option<std::thread::JoinHandle<()>>,
}

pub type Out = Arc<dyn Fn(Event) + Send + Sync>;

impl Line {
    pub fn open(account: Account, out: Out) -> Self {
        let (tx, rx) = channel();
        let a = account.clone();
        let done = std::thread::Builder::new().name(format!("sip-{}", a.id)).spawn(move || Agent::run(a, rx, out)).ok();
        Self { account, tx, done }
    }
    pub fn send(&self, c: Cmd) -> bool {
        self.tx.send(c).is_ok()
    }
    /// Raccroche et se désinscrit, sans attendre.
    pub fn stop(&self) {
        let _ = self.tx.send(Cmd::Stop);
    }
    pub fn finished(&self) -> bool {
        self.done.as_ref().is_none_or(|d| d.is_finished())
    }
    pub fn wait(&mut self) {
        if let Some(d) = self.done.take() {
            let _ = d.join();
        }
    }
}

const T1: Duration = Duration::from_millis(500);
/// Au-delà, une demande restée sans réponse est perdue.
const GIVE_UP: Duration = Duration::from_secs(32);
/// Une sonnerie sans réponse s'arrête d'elle-même.
const RING_OUT: Duration = Duration::from_secs(90);

#[derive(Clone, Copy, PartialEq, Debug)]
enum What {
    Register,
    Invite(u64),
    Cancel(u64),
    Bye,
}

/// Demande envoyée, répétée jusqu'à sa réponse.
struct Pending {
    what: What,
    msg: Msg,
    branch: String,
    to: SocketAddr,
    next: Instant,
    gap: Duration,
    until: Instant,
    /// Déjà répondu en partie : on ne répète plus.
    heard: bool,
    tries: u8,
}

#[derive(Clone, Copy, PartialEq, Debug)]
enum Step {
    /// Entrant : sonne chez nous.
    Offered,
    /// Entrant : pris, accusé de réception attendu.
    Taken,
    /// Sortant : pas encore décroché.
    Calling,
    /// Sortant : raccroché avant la réponse.
    Dropping,
    Up,
}

struct Call {
    id: u64,
    step: Step,
    call_id: String,
    /// `From` et `To` de nos demandes.
    us: String,
    them: String,
    target: String,
    routes: Vec<String>,
    cseq: u32,
    their_cseq: u32,
    media: Arc<Media>,
    codecs: Vec<u8>,
    sdp_version: u32,
    /// Notre dernière réponse à une invitation, répétée jusqu'à l'accusé de réception.
    ok: Option<(Msg, SocketAddr, Instant, Duration, Instant)>,
    invite: Option<(Msg, SocketAddr)>,
    tag: String,
    since: Instant,
    progress: bool,
    ack: Option<(Msg, SocketAddr)>,
    /// Sa fin est déjà annoncée au standard ; il ne reste qu'à la régler avec l'opérateur.
    told: bool,
}

struct Agent {
    a: Account,
    out: Out,
    sock: UdpSocket,
    local: IpAddr,
    port: u16,
    /// Adresse vue par l'opérateur.
    public: Option<SocketAddr>,
    server: Option<SocketAddr>,
    /// Le dernier serveur connu : un appel établi doit pouvoir se raccrocher pendant une panne de connexion.
    last: Option<SocketAddr>,
    servers: Vec<IpAddr>,
    looked_up: Option<Receiver<Vec<SocketAddr>>>,
    pending: Vec<Pending>,
    calls: Vec<Call>,
    /// Réponses déjà données, à redire si la demande est répétée.
    said: HashMap<String, (String, Instant)>,
    /// Refus d'invitations, répétés jusqu'à l'accusé de réception : (branche, réponse, prochain envoi, écart, abandon).
    refused: Vec<(String, Msg, SocketAddr, Instant, Duration, Instant)>,
    reg_id: String,
    reg_seq: u32,
    reg_tag: String,
    reg_at: Option<Instant>,
    reg_fails: u32,
    expires: u32,
    auth: Option<(Challenge, u32)>,
    state: Option<(Reg, String)>,
    alive: Instant,
    /// Adresses étrangères déjà signalées.
    strangers: Vec<IpAddr>,
}

fn token() -> String {
    format!("{:016x}", rand::random::<u64>())
}

impl Agent {
    fn run(a: Account, rx: Receiver<Cmd>, out: Out) {
        // Le port demandé, sinon un voisin : deux comptes, ou un autre logiciel, peuvent vouloir le même.
        let bound = (0..40).map(|k| a.local_port.saturating_add(2 * k)).chain([0]).find_map(|p| UdpSocket::bind(("0.0.0.0", p)).ok());
        let Some(sock) = bound else {
            out(Event::Reg { account: a.id, state: Reg::Error, text: k!("Aucun port réseau disponible").into() });
            return;
        };
        let _ = sock.set_read_timeout(Some(Duration::from_millis(20)));
        let port = sock.local_addr().map_or(0, |x| x.port());
        let mut me = Self {
            expires: a.register_expires.clamp(60, 3600),
            a,
            out,
            sock,
            local: [127, 0, 0, 1].into(),
            port,
            public: None,
            server: None,
            last: None,
            servers: vec![],
            looked_up: None,
            pending: vec![],
            calls: vec![],
            said: HashMap::new(),
            refused: vec![],
            reg_id: token(),
            reg_seq: 0,
            reg_tag: token(),
            reg_at: Some(Instant::now()),
            reg_fails: 0,
            auth: None,
            state: None,
            alive: Instant::now(),
            strangers: vec![],
        };
        me.set_state(Reg::Trying, k!("Connexion…"));
        let mut b = vec![0u8; 65_536];
        loop {
            match me.sock.recv_from(&mut b) {
                Ok((n, from)) => me.receive(&b[..n], from),
                Err(e) if matches!(e.kind(), std::io::ErrorKind::WouldBlock | std::io::ErrorKind::TimedOut | std::io::ErrorKind::ConnectionReset) => {}
                Err(_) => std::thread::sleep(Duration::from_millis(100)),
            }
            loop {
                match rx.try_recv() {
                    Ok(Cmd::Stop) | Err(TryRecvError::Disconnected) => return me.leave(&mut b),
                    Ok(c) => me.command(c),
                    Err(TryRecvError::Empty) => break,
                }
            }
            me.timers();
        }
    }

    fn leave(&mut self, b: &mut [u8]) {
        for id in self.calls.iter().map(|c| c.id).collect::<Vec<_>>() {
            self.hangup(id);
        }
        self.pending.retain(|p| p.what != What::Register);
        if matches!(self.state, Some((Reg::Ok, _))) {
            self.expires = 0;
            self.register();
        }
        let end = Instant::now() + Duration::from_millis(1500);
        while !self.pending.is_empty() && Instant::now() < end {
            if let Ok((n, from)) = self.sock.recv_from(b) {
                self.receive(&b[..n], from);
            }
            self.repeat();
        }
    }

    fn log(&self, text: impl Into<String>) {
        (self.out)(Event::Log { account: self.a.id, text: text.into() });
    }

    fn set_state(&mut self, s: Reg, text: &str) {
        let new = (s, text.to_string());
        if self.state.as_ref() != Some(&new) {
            (self.out)(Event::Reg { account: self.a.id, state: s, text: text.into() });
            self.log(show(text));
            self.state = Some(new);
        }
    }

    fn end(&mut self, id: u64, reason: &str) {
        if let Some(i) = self.calls.iter().position(|c| c.id == id) {
            if self.calls.remove(i).told {
                return;
            }
            self.log(tf!("Appel terminé : {}", show(reason)));
            (self.out)(Event::Ended { call: id, reason: reason.into() });
        }
    }

    // ------------------------------------------------------------ envoi

    fn put(&self, m: &Msg, to: SocketAddr) {
        let r = self.sock.send_to(m.text().as_bytes(), to);
        self.log(match r {
            Ok(_) => format!("→ {}", m.start),
            Err(e) => tf!("→ {} : envoi impossible ({e})", m.start),
        });
    }

    fn uri(&self, user: &str) -> String {
        let host = self.a.server.trim();
        let port = if self.a.port == 5060 { String::new() } else { format!(":{}", self.a.port) };
        if user.is_empty() { format!("sip:{host}{port}") } else { format!("sip:{user}@{host}{port}") }
    }

    fn contact(&self) -> String {
        let at = match self.public {
            Some(p) if self.a.public_contact => p,
            _ => (self.local, self.port).into(),
        };
        format!("<sip:{}@{at}>", self.a.username.trim())
    }

    fn login(&self) -> &str {
        let u = self.a.auth_user.trim();
        if u.is_empty() { self.a.username.trim() } else { u }
    }

    /// Nouvelle demande, prête à partir : `Via` neuf et signature si l'opérateur en a déjà réclamé une.
    fn stamp(&mut self, m: &mut Msg) -> String {
        let branch = format!("z9hG4bK{}", token());
        m.head.retain(|h| !["Via", "Authorization", "Proxy-Authorization"].iter().any(|n| h.0.eq_ignore_ascii_case(n)));
        m.head.insert(0, ("Via".into(), format!("SIP/2.0/UDP {}:{};branch={branch};rport", self.local, self.port)));
        let user = self.login().to_string();
        if let Some((c, n)) = &mut self.auth {
            *n += 1;
            let (h, v) = c.answer(&user, &self.a.password, m.method(), m.uri(), *n);
            m.add(h, v);
        }
        branch
    }

    fn ask(&mut self, what: What, mut m: Msg, to: SocketAddr, tries: u8) {
        let branch = self.stamp(&mut m);
        self.put(&m, to);
        let now = Instant::now();
        self.pending.push(Pending { what, msg: m, branch, to, next: now + T1, gap: T1, until: now + GIVE_UP, heard: false, tries });
    }

    fn base(&self, method: &str, uri: &str, from: &str, to: &str, call_id: &str, seq: u32) -> Msg {
        let mut m = Msg { start: format!("{method} {uri} SIP/2.0"), ..Default::default() };
        m.add("Max-Forwards", "70");
        m.add("From", from);
        m.add("To", to);
        m.add("Call-ID", call_id);
        m.add("CSeq", format!("{seq} {method}"));
        m.add("User-Agent", AGENT);
        m
    }

    /// Demande dans un appel établi : route et destinataire viennent de l'autre bout.
    fn inside(&mut self, i: usize, method: &str, seq: Option<u32>) -> (Msg, SocketAddr) {
        let server = self.server.or(self.last).unwrap_or(([127, 0, 0, 1], 5060).into());
        let c = &mut self.calls[i];
        let seq = seq.unwrap_or_else(|| {
            c.cseq += 1;
            c.cseq
        });
        let (target, us, them, id, routes) = (c.target.clone(), c.us.clone(), c.them.clone(), c.call_id.clone(), c.routes.clone());
        let mut m = self.base(method, &target, &us, &them, &id, seq);
        for r in &routes {
            m.add("Route", r.clone());
        }
        // Un nom à traduire, ou une adresse privée derrière l'opérateur : on repasse par son serveur.
        let next = host_of(routes.first().map_or(target.as_str(), |r| uri_of(r)));
        let to = next.filter(|a| self.servers.contains(&a.ip()) || !crate::media::private(a.ip())).unwrap_or(server);
        (m, to)
    }

    // ------------------------------------------------------------ inscription

    fn register(&mut self) {
        self.reg_at = None;
        if self.a.password.starts_with(secret::MARK) {
            self.set_state(Reg::Error, k!("Mot de passe à entrer de nouveau"));
            return;
        }
        let Some(to) = self.server else {
            self.resolve();
            return;
        };
        self.reg_seq += 1;
        let who = format!("<{}>", self.uri(self.a.username.trim()));
        let mut m = self.base("REGISTER", &self.uri(""), &format!("{who};tag={}", self.reg_tag), &who, &self.reg_id.clone(), self.reg_seq);
        m.add("Contact", self.contact());
        m.add("Expires", self.expires.to_string());
        m.add("Allow", ALLOW);
        self.ask(What::Register, m, to, 0);
    }

    fn resolve(&mut self) {
        if self.looked_up.is_some() {
            return;
        }
        let (tx, rx) = channel();
        let (host, port) = (self.a.server.trim().to_string(), self.a.port);
        // La recherche du nom peut prendre dix secondes : jamais dans le fil des appels.
        std::thread::spawn(move || {
            let v = (host.as_str(), port).to_socket_addrs().map(|a| a.filter(|a| a.is_ipv4()).collect()).unwrap_or_default();
            let _ = tx.send(v);
        });
        self.looked_up = Some(rx);
    }

    fn later(&mut self, why: &str) {
        self.reg_fails += 1;
        let wait = (5u64 << self.reg_fails.min(5)).min(120);
        self.reg_at = Some(Instant::now() + Duration::from_secs(wait));
        self.set_state(Reg::Error, why);
        // L'opérateur a pu changer d'adresse.
        self.server = None;
    }

    fn timers(&mut self) {
        let now = Instant::now();
        if let Some(rx) = &self.looked_up {
            match rx.try_recv() {
                Err(TryRecvError::Empty) => {}
                r => {
                    self.looked_up = None;
                    let v = r.unwrap_or_default();
                    match v.first() {
                        None => self.later(&raw(k!("Serveur « {} » introuvable : vérifiez son nom ou la connexion internet"), self.a.server.trim())),
                        Some(s) => {
                            (self.server, self.last) = (Some(*s), Some(*s));
                            self.servers = v.iter().map(|a| a.ip()).collect();
                            // L'adresse locale par laquelle on joint ce serveur.
                            if let Ok(l) = UdpSocket::bind("0.0.0.0:0").and_then(|u| u.connect(s).and_then(|_| u.local_addr())) {
                                self.local = l.ip();
                            }
                            self.register();
                        }
                    }
                }
            }
        }
        if self.reg_at.is_some_and(|t| t <= now) {
            self.register();
        }
        if now.duration_since(self.alive) > Duration::from_secs(20) {
            self.alive = now;
            // Garde ouverte la porte de la box.
            if let Some(s) = self.server {
                let _ = self.sock.send_to(b"\r\n\r\n", s);
            }
        }
        self.said.retain(|_, (_, t)| now.duration_since(*t) < GIVE_UP);
        self.repeat();
        self.refused.retain(|r| r.5 > now);
        for (_, m, to, next, gap, _) in &mut self.refused {
            if *next <= now {
                *gap = (*gap * 2).min(8 * T1);
                *next = now + *gap;
                let _ = self.sock.send_to(m.text().as_bytes(), *to);
            }
        }

        for i in 0..self.calls.len() {
            let c = &mut self.calls[i];
            if let Some((m, to, next, gap, _)) = &mut c.ok {
                if *next <= now {
                    let (m, to) = (m.clone(), *to);
                    *gap = (*gap * 2).min(8 * T1);
                    *next = now + *gap;
                    self.put(&m, to);
                }
            }
        }
        let stale: Vec<(u64, &str)> = self
            .calls
            .iter()
            .filter_map(|c| match c.step {
                Step::Taken if c.ok.as_ref().is_some_and(|o| o.4 <= now) => Some((c.id, k!("l'opérateur ne confirme pas le décroché"))),
                Step::Offered if now.duration_since(c.since) > Duration::from_secs(300) => Some((c.id, k!("sans réponse"))),
                Step::Calling if now.duration_since(c.since) > RING_OUT => Some((c.id, k!("ne répond pas"))),
                Step::Dropping if now.duration_since(c.since) > GIVE_UP => Some((c.id, k!("annulé"))),
                // Le son s'est arrêté sans que personne ne raccroche : réseau coupé en face.
                Step::Up if c.media.silent_for() > Duration::from_secs(300) && c.media.sending.load(Relaxed) => Some((c.id, k!("plus aucun son reçu depuis cinq minutes"))),
                _ => None,
            })
            .collect();
        for (id, why) in stale {
            if self.calls.iter().any(|c| c.id == id && c.step == Step::Dropping) {
                self.end(id, why);
            } else {
                self.hangup(id);
                self.log(tf!("Appel terminé : {}", show(why)));
                (self.out)(Event::Ended { call: id, reason: why.into() });
                // Un appel sortant reste là le temps que l'opérateur confirme l'annulation.
                self.calls.iter_mut().filter(|c| c.id == id).for_each(|c| c.told = true);
            }
        }
    }

    fn repeat(&mut self) {
        let now = Instant::now();
        let mut dead = vec![];
        for p in &mut self.pending {
            if p.until <= now {
                dead.push(p.branch.clone());
            } else if !p.heard && p.next <= now {
                p.gap = (p.gap * 2).min(8 * T1);
                p.next = now + p.gap;
                let _ = self.sock.send_to(p.msg.text().as_bytes(), p.to);
            }
        }
        for b in dead {
            let Some(i) = self.pending.iter().position(|p| p.branch == b) else { continue };
            match self.pending.remove(i).what {
                What::Register => self.later(k!("Le serveur ne répond pas")),
                What::Invite(id) => self.end(id, k!("le serveur ne répond pas")),
                What::Cancel(_) | What::Bye => {}
            }
        }
    }

    // ------------------------------------------------------------ ordres du standard

    fn command(&mut self, c: Cmd) {
        match c {
            Cmd::Dial { call, number, media } => self.dial(call, &number, media),
            Cmd::Answer(id) => self.answer(id),
            Cmd::Hangup(id) => {
                self.hangup(id);
            }
            Cmd::Stop => {}
        }
    }

    fn codecs(&self) -> Vec<u8> {
        if self.a.codec == "PCMU" { vec![PCMU, PCMA] } else { vec![PCMA, PCMU] }
    }

    fn dial(&mut self, id: u64, number: &str, media: Arc<Media>) {
        let (Some(to), Some((Reg::Ok, _))) = (self.server, &self.state) else {
            let why = match &self.state {
                Some((Reg::Error, t)) => raw(k!("compte non connecté ({})"), t),
                _ => k!("compte pas encore connecté").into(),
            };
            (self.out)(Event::Ended { call: id, reason: why });
            return;
        };
        let codecs = self.codecs();
        media.dtmf.store(101, Relaxed);
        let name = self.a.display_name.replace(['"', '\\', '\r', '\n'], "");
        let us = format!("\"{}\" <{}>;tag={}", name.trim(), self.uri(self.a.username.trim()), token());
        // Le dièse se transmet codé dans une adresse.
        let target = self.uri(&number.replace('#', "%23"));
        let them = format!("<{target}>");
        let c = Call {
            id,
            step: Step::Calling,
            call_id: token(),
            us,
            them,
            target,
            routes: vec![],
            cseq: 1,
            their_cseq: 0,
            media,
            codecs,
            sdp_version: 1,
            ok: None,
            invite: None,
            tag: String::new(),
            since: Instant::now(),
            progress: false,
            ack: None,
            told: false,
        };
        let mut m = self.base("INVITE", &c.target, &c.us, &c.them, &c.call_id, 1);
        m.add("Contact", self.contact());
        m.add("Allow", ALLOW);
        m.add("Content-Type", "application/sdp");
        m.body = self.offer(&c, "sendrecv");
        self.calls.push(c);
        self.ask(What::Invite(id), m, to, 0);
    }

    fn offer(&self, c: &Call, dir: &str) -> String {
        let dt = c.media.dtmf.load(Relaxed);
        let ip = match self.public {
            Some(p) if self.a.public_contact => p.ip(),
            _ => self.local,
        };
        Sdp::write(ip, c.media.port, &c.codecs, (dt != NO_DTMF).then_some(dt), c.sdp_version, dir)
    }

    fn answer(&mut self, id: u64) {
        let Some(i) = self.calls.iter().position(|c| c.id == id && c.step == Step::Offered) else { return };
        let Some((inv, from)) = self.calls[i].invite.clone() else { return };
        let mut r = inv.reply(200, "OK", &self.calls[i].tag, from);
        r.add("Contact", self.contact());
        r.add("Allow", ALLOW);
        session_timer(&inv, &mut r);
        r.add("Content-Type", "application/sdp");
        r.body = self.offer(&self.calls[i], "sendrecv");
        self.put(&r, from);
        let now = Instant::now();
        let c = &mut self.calls[i];
        c.step = Step::Taken;
        c.media.start_clock();
        c.ok = Some((r.clone(), from, now + T1, T1, now + GIVE_UP));
        self.said.insert(inv.branch() + "INVITE", (r.text(), now));
    }

    fn hangup(&mut self, id: u64) {
        let Some(i) = self.calls.iter().position(|c| c.id == id) else { return };
        match self.calls[i].step {
            Step::Offered => {
                if let Some((inv, from)) = self.calls[i].invite.clone() {
                    let tag = self.calls[i].tag.clone();
                    self.finish(&inv, 486, "Busy Here", &tag, from);
                }
                self.calls.remove(i);
            }
            Step::Calling => {
                self.calls[i].step = Step::Dropping;
                self.calls[i].since = Instant::now();
                self.cancel(id);
            }
            Step::Dropping => {}
            Step::Taken | Step::Up => {
                let (m, to) = self.inside(i, "BYE", None);
                self.ask(What::Bye, m, to, 0);
                self.calls.remove(i);
            }
        }
    }

    /// Annule une invitation. Avant la première réponse, la norme demande d'attendre.
    fn cancel(&mut self, id: u64) {
        let Some(p) = self.pending.iter().find(|p| p.what == What::Invite(id) && p.heard) else { return };
        let (inv, to, branch) = (p.msg.clone(), p.to, p.branch.clone());
        let mut m = Msg { start: format!("CANCEL {} SIP/2.0", inv.uri()), ..Default::default() };
        m.add("Via", inv.get("Via"));
        for n in ["Max-Forwards", "From", "To", "Call-ID"] {
            m.add(n, inv.get(n));
        }
        m.add("CSeq", format!("{} CANCEL", inv.cseq().0));
        self.put(&m, to);
        let now = Instant::now();
        self.pending.push(Pending { what: What::Cancel(id), msg: m, branch: branch + "-c", to, next: now + T1, gap: T1, until: now + GIVE_UP, heard: false, tries: 0 });
    }

    /// Réponse finale, gardée pour être redite, et répétée jusqu'à l'accusé si c'est un refus d'invitation.
    fn finish(&mut self, req: &Msg, code: u16, text: &str, tag: &str, to: SocketAddr) {
        let r = req.reply(code, text, tag, to);
        self.put(&r, to);
        let now = Instant::now();
        self.said.insert(req.branch() + req.method(), (r.text(), now));
        if req.method() == "INVITE" {
            self.refused.push((req.branch(), r, to, now + T1, T1, now + GIVE_UP));
        }
    }

    // ------------------------------------------------------------ réception

    fn receive(&mut self, b: &[u8], from: SocketAddr) {
        let Some(m) = Msg::parse(b) else { return };
        match m.code() {
            Some(code) => self.response(m, code, from),
            None => self.request(m, from),
        }
    }

    fn response(&mut self, m: Msg, code: u16, from: SocketAddr) {
        let (branch, (_, method)) = (m.branch(), m.cseq());
        let branch = if method == "CANCEL" { branch + "-c" } else { branch };
        let Some(i) = self.pending.iter().position(|p| p.branch == branch) else {
            // 200 répété : notre accusé de réception s'est perdu.
            if method == "INVITE" && code >= 200 {
                if let Some((a, to)) = self.calls.iter().find(|c| c.call_id == m.get("Call-ID")).and_then(|c| c.ack.clone()) {
                    self.put(&a, to);
                }
            }
            return;
        };
        self.log(format!("← {}", m.start));
        if let Some(via) = m.all("Via").first() {
            let ip = param(via, "received").and_then(|r| r.parse().ok());
            let port = param(via, "rport").and_then(|r| r.parse().ok());
            if let (Some(ip), Some(port)) = (ip, port) {
                self.public = Some(SocketAddr::new(ip, port));
            }
        }
        if code < 200 {
            self.pending[i].heard = true;
            if let What::Invite(id) = self.pending[i].what {
                self.pending[i].until = Instant::now() + RING_OUT + GIVE_UP;
                self.progress(id, &m, code);
            }
            return;
        }
        let p = self.pending.remove(i);
        if matches!(code, 401 | 407) && matches!(p.what, What::Register | What::Invite(_) | What::Bye) {
            if let What::Invite(_) = p.what {
                self.ack_refusal(&p, &m);
            }
            let fresh = Challenge::of(&m);
            let known = self.auth.as_ref().is_some_and(|(c, _)| fresh.as_ref().is_some_and(|f| f.nonce == c.nonce && f.proxy == c.proxy));
            if let Some(c) = fresh.filter(|c| p.tries < 2 && !(known && !c.stale) && (p.tries == 0 || c.stale)) {
                self.auth = Some((c, 0));
                let mut again = p.msg.clone();
                let seq = p.msg.cseq().0 + 1;
                match p.what {
                    What::Register => self.reg_seq = seq,
                    What::Invite(id) => {
                        if let Some(c) = self.calls.iter_mut().find(|c| c.id == id) {
                            c.cseq = seq;
                            // Raccroché entre-temps : inutile de rappeler.
                            if c.step == Step::Dropping {
                                return self.end(id, k!("annulé"));
                            }
                        }
                    }
                    _ => {}
                }
                again.set("CSeq", format!("{seq} {}", p.msg.method()));
                return self.ask(p.what, again, p.to, p.tries + 1);
            }
            self.auth = None;
        }
        match p.what {
            What::Register => self.registered(&m, code),
            What::Invite(id) => self.invited(id, &p, m, code, from),
            What::Cancel(_) | What::Bye => {}
        }
    }

    fn registered(&mut self, m: &Msg, code: u16) {
        match code {
            200..=299 => {
                if self.expires == 0 {
                    return;
                }
                // L'opérateur peut compléter notre adresse (`;transport=udp`) ou la réécrire.
                let (all, ours) = (m.all("Contact"), self.contact());
                let same = |c: &&String| user_of(c) == user_of(&ours) && host_of(uri_of(c)) == host_of(uri_of(&ours));
                let mine = all.iter().find(same).or_else(|| all.first().filter(|_| all.len() == 1));
                let sec = mine.and_then(|c| param(c, "expires")).or_else(|| Some(m.get("Expires").into())).and_then(|e| e.parse::<u64>().ok());
                let sec = sec.filter(|s| *s > 0).unwrap_or(self.expires as u64);
                let first = self.reg_fails > 0 || !matches!(self.state, Some((Reg::Ok, _)));
                self.reg_fails = 0;
                // Bien avant la fin : une réémission doit encore tenir dedans.
                let mut next = (sec * 3 / 4).max(10).min(sec.saturating_sub(5).max(5));
                if first && self.a.public_contact {
                    next = 1;
                }
                self.reg_at = Some(Instant::now() + Duration::from_secs(next));
                self.set_state(Reg::Ok, k!("Connecté"));
            }
            // La durée réclamée, une fois. Si l'opérateur la refuse aussi, on attend comme pour les autres refus.
            423 if self.expires > 0 && m.get("Min-Expires").parse().unwrap_or(3600).min(86_400) > self.expires => {
                self.expires = m.get("Min-Expires").parse().unwrap_or(3600).min(86_400);
                self.register();
            }
            401 | 407 | 403 => {
                // Insister ferait bloquer l'adresse par l'opérateur.
                self.set_state(Reg::Error, k!("Identifiant ou mot de passe refusé"));
                self.reg_at = Some(Instant::now() + Duration::from_secs(300));
            }
            404 => self.later(k!("Ce compte n'existe pas chez l'opérateur")),
            c => self.later(&raw(k!("L'opérateur refuse la connexion ({})"), c)),
        }
    }

    fn progress(&mut self, id: u64, m: &Msg, code: u16) {
        let Some(i) = self.calls.iter().position(|c| c.id == id) else { return };
        if self.calls[i].step == Step::Dropping {
            if !self.pending.iter().any(|p| p.what == What::Cancel(id)) {
                self.cancel(id);
            }
            return;
        }
        // Annonce ou tonalité de l'opérateur avant le décroché.
        if let Some(s) = Sdp::parse(&m.body) {
            self.agree(i, &s);
        }
        if code >= 180 && !self.calls[i].progress {
            self.calls[i].progress = true;
            (self.out)(Event::Progress { call: id });
        }
    }

    fn agree(&mut self, i: usize, s: &Sdp) -> bool {
        let ours = self.codecs();
        let c = &mut self.calls[i];
        let Some(pt) = s.codecs.iter().copied().find(|p| ours.contains(p)) else { return false };
        // À préférence égale des deux côtés, la nôtre passe.
        let pt = if s.codecs.contains(&ours[0]) { ours[0] } else { pt };
        c.codecs = vec![pt];
        c.media.codec.store(pt, Relaxed);
        c.media.dtmf.store(s.dtmf.unwrap_or(NO_DTMF), Relaxed);
        c.media.sending.store(s.receives, Relaxed);
        c.media.set_remote(s.addr);
        true
    }

    fn ack_refusal(&self, p: &Pending, m: &Msg) {
        let mut a = Msg { start: format!("ACK {} SIP/2.0", p.msg.uri()), ..Default::default() };
        a.add("Via", p.msg.get("Via"));
        a.add("Max-Forwards", "70");
        a.add("From", p.msg.get("From"));
        a.add("To", m.get("To"));
        a.add("Call-ID", p.msg.get("Call-ID"));
        a.add("CSeq", format!("{} ACK", p.msg.cseq().0));
        self.put(&a, p.to);
    }

    fn invited(&mut self, id: u64, p: &Pending, m: Msg, code: u16, _from: SocketAddr) {
        if code >= 300 {
            if !matches!(code, 401 | 407) {
                self.ack_refusal(p, &m);
            }
            let dropped = self.calls.iter().any(|c| c.id == id && c.step == Step::Dropping);
            return self.end(id, &if dropped { k!("annulé").into() } else { reason(code) });
        }
        let Some(i) = self.calls.iter().position(|c| c.id == id) else { return };
        {
            let c = &mut self.calls[i];
            c.them = m.get("To").into();
            if let Some(t) = m.all("Contact").first() {
                c.target = uri_of(t).into();
            }
            c.routes = m.all("Record-Route");
            c.routes.reverse();
        }
        let seq = p.msg.cseq().0;
        let (mut a, to) = self.inside(i, "ACK", Some(seq));
        self.stamp(&mut a);
        self.put(&a, to);
        self.calls[i].ack = Some((a, to));
        // Décroché juste au moment où on raccrochait.
        if self.calls[i].step == Step::Dropping {
            self.calls[i].step = Step::Up;
            let told = self.calls[i].told;
            self.hangup(id);
            if !told {
                (self.out)(Event::Ended { call: id, reason: k!("annulé").into() });
            }
            return;
        }
        let good = Sdp::parse(&m.body).is_some_and(|s| self.agree(i, &s)) || (m.body.trim().is_empty() && self.calls[i].codecs.len() == 1);
        self.calls[i].step = Step::Up;
        if good {
            (self.out)(Event::Connected { call: id });
        } else {
            self.hangup(id);
            (self.out)(Event::Ended { call: id, reason: reason(488) });
        }
    }

    fn request(&mut self, m: Msg, from: SocketAddr) {
        let method = m.method().to_string();
        let key = m.branch() + &method;
        if method != "ACK" {
            if let Some((old, _)) = self.said.get(&key) {
                let _ = self.sock.send_to(old.as_bytes(), from);
                return;
            }
        }
        // Les robots qui balayent internet n'obtiennent aucune réponse.
        if !self.friend(&m, from.ip()) {
            return;
        }
        self.log(format!("← {}", m.start));
        if method == "ACK" {
            let b = m.branch();
            self.refused.retain(|r| r.0 != b);
        }
        let tagged = param(m.get("To"), "tag").is_some();
        let at = self.calls.iter().position(|c| c.call_id == m.get("Call-ID"));
        let tag = at.map(|i| self.calls[i].tag.clone()).filter(|t| !t.is_empty()).unwrap_or_else(token);
        match (method.as_str(), at) {
            ("INVITE", None) if !tagged => self.incoming(m, from),
            ("INVITE" | "UPDATE", Some(i)) if tagged && matches!(self.calls[i].step, Step::Up | Step::Taken) => self.renegotiate(i, m, from),
            // Même invitation arrivée par un second chemin.
            ("INVITE", Some(_)) => self.finish(&m, 482, "Loop Detected", &tag, from),
            ("ACK", Some(i)) => {
                if self.calls[i].step == Step::Taken || self.calls[i].ok.is_some() {
                    self.calls[i].ok = None;
                    let first = self.calls[i].step == Step::Taken;
                    self.calls[i].step = Step::Up;
                    if let Some(s) = Sdp::parse(&m.body) {
                        self.agree(i, &s);
                    }
                    if first {
                        self.calls[i].media.start_clock();
                    }
                }
            }
            ("ACK", None) => {}
            ("CANCEL", Some(i)) => {
                self.finish(&m, 200, "OK", &tag, from);
                if self.calls[i].step == Step::Offered {
                    if let Some((inv, back)) = self.calls[i].invite.clone() {
                        self.finish(&inv, 487, "Request Terminated", &tag, back);
                    }
                    let id = self.calls[i].id;
                    // Pris sur un autre poste : ce n'est pas un appel manqué comme un autre.
                    let elsewhere = m.get("Reason").to_ascii_lowercase().contains("completed elsewhere");
                    self.end(id, if elsewhere { k!("pris sur un autre poste") } else { k!("l'auditeur a raccroché") });
                }
            }
            ("BYE", Some(i)) => {
                self.finish(&m, 200, "OK", &tag, from);
                let id = self.calls[i].id;
                self.end(id, k!("l'auditeur a raccroché"));
            }
            ("BYE" | "CANCEL" | "INVITE" | "UPDATE", _) => self.finish(&m, 481, "Call/Transaction Does Not Exist", &tag, from),
            ("OPTIONS" | "INFO" | "NOTIFY", _) => {
                let mut r = m.reply(200, "OK", &tag, from);
                r.add("Allow", ALLOW);
                r.add("Accept", "application/sdp");
                self.put(&r, from);
                self.said.insert(key, (r.text(), Instant::now()));
            }
            ("REFER", _) => self.finish(&m, 603, "Decline", &tag, from),
            _ => {
                let mut r = m.reply(405, "Method Not Allowed", &tag, from);
                r.add("Allow", ALLOW);
                self.put(&r, from);
            }
        }
    }

    /// L'opérateur, ou l'autre bout d'un appel en cours. Connaître notre numéro ne suffit pas : il est public.
    fn friend(&mut self, m: &Msg, ip: IpAddr) -> bool {
        // Un opérateur a souvent plusieurs machines côte à côte.
        let near = |a: &IpAddr| match (a, ip) {
            (IpAddr::V4(a), IpAddr::V4(b)) => a.octets()[..3] == b.octets()[..3],
            _ => *a == ip,
        };
        let from = param(m.get("From"), "tag");
        let ours = |c: &Call| c.call_id == m.get("Call-ID") && from.is_some() && param(&c.them, "tag") == from;
        if self.servers.iter().any(near) || self.calls.iter().any(ours) {
            return true;
        }
        let named = [self.a.username.trim(), self.login()].contains(&user_of(m.uri()).as_str());
        if named && self.a.any_source {
            return true;
        }
        if named && m.method() == "INVITE" && self.strangers.len() < 20 && !self.strangers.contains(&ip) {
            self.strangers.push(ip);
            (self.out)(Event::Warn { text: tf!("Appel ignoré : il vient de {ip}, qui n'est pas le serveur de votre opérateur. S'il était vrai, voir Comptes VoIP, Réglages avancés") });
        }
        false
    }

    fn incoming(&mut self, m: Msg, from: SocketAddr) {
        self.put(&m.reply(100, "Trying", "", from), from);
        let tag = token();
        let media = match Media::new(self.a.rtp_port_start) {
            Ok(x) => x,
            Err(e) => {
                self.log(e);
                return self.finish(&m, 500, "Server Internal Error", &tag, from);
            }
        };
        let f = m.get("From").to_string();
        let mut number = user_of(&f);
        let mut name = name_of(&f);
        // Beaucoup d'opérateurs mettent le vrai numéro ici quand `From` porte autre chose.
        let sure = m.get("P-Asserted-Identity");
        let digits = |s: &str| !s.is_empty() && s.chars().all(|c| c.is_ascii_digit() || "+*#".contains(c));
        let hidden = number.to_ascii_lowercase().contains("anonymous") || name.to_ascii_lowercase().contains("anonymous") || (m.get("Privacy").contains("id") && !digits(&number));
        if hidden {
            (number, name) = (String::new(), String::new());
        } else if !digits(&number) && digits(&user_of(sure)) {
            number = user_of(sure);
        }
        // Un nom qui ne fait que répéter le numéro n'apprend rien.
        if crate::model::same_number(&name, &number) && name.chars().all(|c| c.is_ascii_digit() || "+ .-".contains(c)) {
            name.clear();
        }
        let id = next_call();
        let mut routes = m.all("Record-Route");
        routes.dedup();
        let c = Call {
            id,
            step: Step::Offered,
            call_id: m.get("Call-ID").into(),
            us: format!("{};tag={tag}", m.get("To")),
            them: f,
            target: m.all("Contact").first().map_or_else(|| uri_of(m.get("From")).to_string(), |c| uri_of(c).into()),
            routes,
            cseq: 0,
            their_cseq: m.cseq().0,
            media: media.clone(),
            codecs: self.codecs(),
            sdp_version: 1,
            ok: None,
            invite: Some((m.clone(), from)),
            tag: tag.clone(),
            since: Instant::now(),
            progress: false,
            ack: None,
            told: false,
        };
        self.calls.push(c);
        let i = self.calls.len() - 1;
        // Sans description du son, c'est à nous de proposer ; la réponse viendra avec l'accusé.
        media.dtmf.store(101, Relaxed);
        if !m.body.trim().is_empty() && !Sdp::parse(&m.body).is_some_and(|s| self.agree(i, &s)) {
            self.calls.pop();
            return self.finish(&m, 488, "Not Acceptable Here", &tag, from);
        }
        let mut r = m.reply(180, "Ringing", &tag, from);
        r.add("Contact", self.contact());
        self.put(&r, from);
        self.said.insert(m.branch() + "INVITE", (r.text(), Instant::now() + Duration::from_secs(300)));
        (self.out)(Event::Incoming { account: self.a.id, call: id, number, name, media });
    }

    /// L'opérateur change le chemin du son, met en attente, ou vérifie simplement que l'appel vit encore.
    fn renegotiate(&mut self, i: usize, m: Msg, from: SocketAddr) {
        let tag = self.calls[i].tag.clone();
        if m.cseq().0 <= self.calls[i].their_cseq && self.calls[i].their_cseq > 0 {
            return self.finish(&m, 500, "Server Internal Error", &tag, from);
        }
        self.calls[i].their_cseq = m.cseq().0;
        if let Some(t) = m.all("Contact").first() {
            self.calls[i].target = uri_of(t).into();
        }
        let mut dir = "sendrecv";
        if let Some(s) = Sdp::parse(&m.body) {
            if !self.agree(i, &s) {
                return self.finish(&m, 488, "Not Acceptable Here", &tag, from);
            }
            dir = match (s.sends, s.receives) {
                (true, true) => "sendrecv",
                (true, false) => "recvonly",
                (false, true) => "sendonly",
                _ => "inactive",
            };
            self.calls[i].sdp_version += 1;
        }
        let mut r = m.reply(200, "OK", &tag, from);
        r.add("Contact", self.contact());
        r.add("Allow", ALLOW);
        session_timer(&m, &mut r);
        if m.method() == "INVITE" || !m.body.trim().is_empty() {
            r.add("Content-Type", "application/sdp");
            r.body = self.offer(&self.calls[i], dir);
        }
        self.put(&r, from);
        let now = Instant::now();
        self.said.insert(m.branch() + m.method(), (r.text(), now));
        if m.method() == "INVITE" {
            self.calls[i].ok = Some((r, from, now + T1, T1, now + GIVE_UP));
        }
    }
}

const AGENT: &str = concat!("RT-Voip/", env!("CARGO_PKG_VERSION"));
const ALLOW: &str = "INVITE, ACK, CANCEL, BYE, OPTIONS, UPDATE, INFO, NOTIFY";

/// L'opérateur surveille la durée de l'appel : c'est lui qui le rafraîchit.
fn session_timer(req: &Msg, r: &mut Msg) {
    let e = req.get("Session-Expires");
    if !e.is_empty() && req.all("Supported").iter().any(|s| s.eq_ignore_ascii_case("timer")) {
        r.add("Session-Expires", format!("{};refresher=uac", e.split(';').next().unwrap_or("1800")));
        r.add("Require", "timer");
    }
}

#[cfg(test)]
#[path = "sip_tests.rs"]
mod tests;
